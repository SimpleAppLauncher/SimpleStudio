#!/usr/bin/env python3
"""Discover local models and write a JSON inventory (Discovery & metadata phase).

Standard library only. Scans ~/.lmstudio/models, treating each non-hidden
directory as an organisation and each of its non-hidden children (file or
directory) as a model entry. No model weights are loaded: GGUF files are read
header-only and MLX directories are inspected via their small JSON sidecars.
"""

from __future__ import annotations

import json
import os
import struct
import sys
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Callable

MODELS_ROOT = Path.home() / ".lmstudio" / "models"
OUTPUT_PATH = Path.home() / "code" / "SimpleStudio" / "artifacts" / "models-inventory.json"
SOURCE = "lmstudio"
MAX_CONFIG_DEPTH = 2  # "a couple of levels" for quantized MLX layouts

# ---------------------------------------------------------------------------
# Small helpers
# ---------------------------------------------------------------------------


def human_size(num_bytes: int) -> str:
    """Return e.g. '7.8 GB' using binary units (the convention du uses)."""
    size = float(num_bytes)
    for unit in ("B", "KB", "MB", "GB", "TB", "PB"):
        if size < 1024.0 or unit == "PB":
            if unit == "B":
                return f"{int(size)} B"
            return f"{size:.1f} {unit}"
        size /= 1024.0
    return f"{size:.1f} PB"


def dir_size(path: Path) -> int:
    """Sum file sizes below *path*, tolerating unreadable entries."""
    total = 0
    for root, dirs, files in os.walk(path, followlinks=False):
        dirs[:] = [d for d in dirs if not d.startswith(".")]
        for filename in files:
            if filename.startswith("."):
                continue
            try:
                total += (Path(root) / filename).stat().st_size
            except OSError:
                pass
    return total


def find_files(
    root: Path, predicate: Callable[[str], bool], max_depth: int = MAX_CONFIG_DEPTH
) -> list[Path]:
    """Find matching files up to *max_depth* levels below *root*."""
    found: list[Path] = []
    root_depth = len(root.parts)
    for current, dirs, files in os.walk(root, followlinks=False):
        depth = len(Path(current).parts) - root_depth
        dirs[:] = [
            d for d in dirs if not d.startswith(".") and d != "__pycache__"
        ]
        if depth >= max_depth:
            dirs[:] = []
        for filename in files:
            if not filename.startswith(".") and predicate(filename):
                found.append(Path(current) / filename)
    return sorted(found)


def read_json(path: Path) -> dict[str, Any] | None:
    try:
        with path.open("r", encoding="utf-8", errors="replace") as handle:
            data = json.load(handle)
        return data if isinstance(data, dict) else None
    except (OSError, ValueError):
        return None


# ---------------------------------------------------------------------------
# GGUF header parser (reads only the header + metadata KV block)
# ---------------------------------------------------------------------------

GGUF_MAGIC = b"GGUF"

# ggml file-type values as stored in `general.file_type` (llama.cpp ftype enum).
GGUF_FILE_TYPES = {
    0: "F32",
    1: "F16",
    2: "Q4_0",
    3: "Q4_1",
    7: "Q8_0",
    8: "Q5_0",
    9: "Q5_1",
    10: "Q2_K",
    11: "Q3_K_S",
    12: "Q3_K_M",
    13: "Q3_K_L",
    14: "Q4_K_S",
    15: "Q4_K_M",
    16: "Q5_K_S",
    17: "Q5_K_M",
    18: "Q6_K",
    19: "IQ2_XXS",
    20: "IQ2_XS",
    21: "Q2_K_S",
    22: "IQ3_XS",
    23: "IQ3_XXS",
    24: "IQ1_S",
    25: "IQ4_NL",
    26: "IQ3_S",
    27: "IQ3_M",
    28: "IQ2_S",
    29: "IQ2_M",
    30: "IQ4_XS",
    31: "IQ1_M",
    32: "BF16",
    36: "TQ1_0",
    37: "TQ2_0",
    38: "MXFP4_MOE",
    39: "NVFP4",
    40: "Q1_0",
    41: "Q2_0",
    42: "F8_E4M3",
    1024: "GUESSED",
}

# GGUF value type ids.
T_UINT8, T_INT8, T_UINT16, T_INT16, T_UINT32, T_INT32, T_FLOAT32 = range(7)
T_BOOL, T_STRING, T_ARRAY, T_UINT64, T_INT64, T_FLOAT64 = range(7, 13)
FIXED_SIZES = {
    T_UINT8: 1,
    T_INT8: 1,
    T_UINT16: 2,
    T_INT16: 2,
    T_UINT32: 4,
    T_INT32: 4,
    T_FLOAT32: 4,
    T_BOOL: 1,
    T_UINT64: 8,
    T_INT64: 8,
    T_FLOAT64: 8,
}
WANTED_GGUF_KEYS = {"general.architecture", "general.file_type", "general.name"}


def _read_exact(handle, count: int) -> bytes:
    data = handle.read(count)
    if len(data) != count:
        raise ValueError("truncated GGUF header")
    return data


def _read_string(handle) -> str:
    length = struct.unpack("<Q", _read_exact(handle, 8))[0]
    if length > 1 << 20:  # metadata strings are small; guard against nonsense
        raise ValueError("implausible GGUF string length")
    return _read_exact(handle, length).decode("utf-8", "replace")


def _skip_value(handle, vtype: int, depth: int = 0) -> None:
    """Advance past a metadata value without reading it into memory."""
    if depth > 4:
        raise ValueError("GGUF value nesting too deep")
    if vtype in FIXED_SIZES:
        handle.seek(FIXED_SIZES[vtype], os.SEEK_CUR)
    elif vtype == T_STRING:
        length = struct.unpack("<Q", _read_exact(handle, 8))[0]
        handle.seek(length, os.SEEK_CUR)
    elif vtype == T_ARRAY:
        # GGUF stores the element type first, then the element count.
        element_type = struct.unpack("<I", _read_exact(handle, 4))[0]
        count = struct.unpack("<Q", _read_exact(handle, 8))[0]
        if element_type in FIXED_SIZES:
            handle.seek(count * FIXED_SIZES[element_type], os.SEEK_CUR)
        else:
            for _ in range(count):
                _skip_value(handle, element_type, depth + 1)
    else:
        raise ValueError(f"unknown GGUF value type {vtype}")


def _read_value(handle, vtype: int, depth: int = 0) -> Any:
    """Read a metadata value we actually care about."""
    if depth > 4:
        raise ValueError("GGUF value nesting too deep")
    if vtype == T_STRING:
        return _read_string(handle)
    if vtype == T_BOOL:
        return bool(_read_exact(handle, 1)[0])
    if vtype in (T_UINT8, T_UINT16, T_UINT32, T_UINT64):
        return struct.unpack(
            {1: "<B", 2: "<H", 4: "<I", 8: "<Q"}[FIXED_SIZES[vtype]],
            _read_exact(handle, FIXED_SIZES[vtype]),
        )[0]
    if vtype in (T_INT8, T_INT16, T_INT32, T_INT64):
        return struct.unpack(
            {1: "<b", 2: "<h", 4: "<i", 8: "<q"}[FIXED_SIZES[vtype]],
            _read_exact(handle, FIXED_SIZES[vtype]),
        )[0]
    if vtype == T_FLOAT32:
        return struct.unpack("<f", _read_exact(handle, 4))[0]
    if vtype == T_FLOAT64:
        return struct.unpack("<d", _read_exact(handle, 8))[0]
    if vtype == T_ARRAY:
        # GGUF stores the element type first, then the element count.
        element_type = struct.unpack("<I", _read_exact(handle, 4))[0]
        count = struct.unpack("<Q", _read_exact(handle, 8))[0]
        if count > 1_000_000:
            raise ValueError("implausible GGUF array length")
        return [_read_value(handle, element_type, depth + 1) for _ in range(count)]
    raise ValueError(f"unknown GGUF value type {vtype}")


def parse_gguf_header(path: Path) -> dict[str, Any] | None:
    """Return header metadata for a GGUF file, or None if it is not GGUF."""
    try:
        with path.open("rb") as handle:
            if _read_exact(handle, 4) != GGUF_MAGIC:
                return None
            version = struct.unpack("<I", _read_exact(handle, 4))[0]
            tensor_count = struct.unpack("<Q", _read_exact(handle, 8))[0]
            kv_count = struct.unpack("<Q", _read_exact(handle, 8))[0]

            result: dict[str, Any] = {
                "file": path.name,
                "size": path.stat().st_size,
                "version": version,
                "tensor_count": tensor_count,
            }
            for _ in range(kv_count):
                key = _read_string(handle)
                vtype = struct.unpack("<I", _read_exact(handle, 4))[0]
                if key in WANTED_GGUF_KEYS:
                    result[key] = _read_value(handle, vtype)
                else:
                    _skip_value(handle, vtype)
            # Deliberately stop here: tensor info and weight data are not read.
            return result
    except (OSError, ValueError, struct.error) as exc:
        print(f"warning: could not parse GGUF header {path}: {exc}", file=sys.stderr)
        return None


# ---------------------------------------------------------------------------
# MLX / safetensors directory parser
# ---------------------------------------------------------------------------

CONFIG_KEYS = (
    "architectures",
    "model_type",
    "dtype",
    "torch_dtype",
    "vocab_size",
    "hidden_size",
    "num_hidden_layers",
    "num_attention_heads",
    "num_key_value_heads",
    "intermediate_size",
    "max_position_embeddings",
    "quantization",
    "quantization_config",
    "schema_version",
)


def parse_mlx_dir(path: Path) -> dict[str, Any]:
    """Inspect config/tokenizer sidecars and estimate the parameter count."""
    meta: dict[str, Any] = {}

    # mix.json is the preferred source; config.json is the common fallback.
    config_source: Path | None = None
    for filename in ("mix.json", "config.json"):
        matches = find_files(path, lambda name, f=filename: name == f)
        if matches:
            config_source = matches[0]
            break

    config: dict[str, Any] = {}
    if config_source is not None:
        raw = read_json(config_source) or {}
        for key in CONFIG_KEYS:
            if key in raw:
                config[key] = raw[key]
        for section in ("text_config", "vision_config", "audio_config"):
            nested = raw.get(section)
            if isinstance(nested, dict):
                config[section] = {
                    key: nested[key] for key in CONFIG_KEYS if key in nested
                }
        meta["config_source"] = config_source.relative_to(path).as_posix()
    if config:
        meta["config"] = config

    tokenizer_files = find_files(path, lambda name: name == "tokenizer.json")
    vocab_size: int | None = None
    tokenizer_name: str | None = None
    if tokenizer_files:
        tokenizer = read_json(tokenizer_files[0]) or {}
        tokenizer_name = tokenizer.get("name")
        model = tokenizer.get("model")
        if isinstance(model, dict):
            vocab = model.get("vocab")
            if isinstance(vocab, dict):
                vocab_size = len(vocab)
            elif isinstance(vocab, list):
                vocab_size = len(vocab)
            if vocab_size is None and isinstance(model.get("vocab_size"), int):
                vocab_size = model["vocab_size"]
        if vocab_size is None:
            for section in ("text_config",):
                candidate = config.get(section, {}).get("vocab_size")
                if isinstance(candidate, int):
                    vocab_size = candidate
                    break
        if vocab_size is None and isinstance(config.get("vocab_size"), int):
            vocab_size = config["vocab_size"]
        meta["tokenizer"] = {
            "source": tokenizer_files[0].relative_to(path).as_posix(),
            "name": tokenizer_name,
            "vocab_size": vocab_size,
        }

    shards = find_files(path, lambda name: name.endswith(".safetensors"))
    safetensors_bytes = 0
    for shard in shards:
        try:
            safetensors_bytes += shard.stat().st_size
        except OSError:
            pass
    meta["safetensors_files"] = len(shards)
    meta["safetensors_bytes"] = safetensors_bytes

    # Estimate params from the weight bytes. Prefer the config's declared
    # quantisation bit-width; assume 16-bit weights when it is not declared.
    bits: int | None = None
    for key in ("quantization", "quantization_config"):
        quant = config.get(key)
        if isinstance(quant, dict) and isinstance(quant.get("bits"), int):
            bits = quant["bits"]
            break
    bytes_per_param = 8 / bits if bits else 2.0
    if safetensors_bytes:
        meta["params_estimate_b"] = round(
            safetensors_bytes * bytes_per_param / 1_000_000_000, 2
        )
        meta["params_estimate_basis"] = f"{bits}-bit" if bits else "16-bit (assumed)"

    return meta


# ---------------------------------------------------------------------------
# Enumeration and classification
# ---------------------------------------------------------------------------


def looks_like_gguf(path: Path) -> bool:
    try:
        with path.open("rb") as handle:
            return handle.read(4) == GGUF_MAGIC
    except OSError:
        return False


def detect_format(path: Path) -> tuple[str, list[Path]]:
    """Return (format, gguf files) for a model entry (file or directory)."""
    if path.is_file():
        name = path.name.lower()
        if name.endswith(".gguf") or looks_like_gguf(path):
            return "gguf", [path]
        if name.endswith(".safetensors"):
            return "safetensors", []
        if name.endswith(".dcp") or ".dcp" in name:
            return "dcp", []
        return "other", []

    gguf_files = find_files(path, lambda name: name.endswith(".gguf"))
    if gguf_files:
        return "gguf", gguf_files
    if find_files(path, lambda name: name == "mix.json"):
        return "mlx", []
    if find_files(path, lambda name: name.endswith(".dcp")):
        return "dcp", []
    shards = find_files(path, lambda name: name.endswith(".safetensors"))
    if shards:
        config = read_json(path / "config.json") or read_json(path / "mix.json") or {}
        quantized = any(
            isinstance(config.get(key), dict) for key in ("quantization", "quantization_config")
        )
        mlx_named = "mlx" in path.name.lower()
        npz_shards = find_files(path, lambda name: name.endswith(".npz"))
        if quantized or mlx_named or npz_shards:
            return "mlx", []
        return "safetensors", []
    return "other", []


def build_entry(path: Path, org: str | None) -> dict[str, Any]:
    fmt, gguf_files = detect_format(path)
    try:
        size = path.stat().st_size if path.is_file() else dir_size(path)
    except OSError:
        size = 0

    entry: dict[str, Any] = {
        "name": path.name,
        "path": str(path.resolve()),
        "size": size,
        "size_human": human_size(size),
        "format": fmt,
        "source": SOURCE,
    }
    if org is not None:
        entry["org"] = org

    metadata: dict[str, Any] = {}
    if fmt == "gguf" and gguf_files:
        parsed = [p for p in (parse_gguf_header(f) for f in gguf_files) if p]
        if parsed:
            main = max(parsed, key=lambda item: item.get("size", 0))
            for source_key, target_key in (
                ("version", "gguf_version"),
                ("tensor_count", "tensor_count"),
                ("general.architecture", "architecture"),
                ("general.file_type", "file_type"),
                ("general.name", "model_name"),
            ):
                if source_key in main:
                    metadata[target_key] = main[source_key]
            file_type = main.get("general.file_type")
            if isinstance(file_type, int):
                metadata["file_type_name"] = GGUF_FILE_TYPES.get(
                    file_type, f"unknown({file_type})"
                )
            metadata["files"] = parsed
    elif fmt in ("mlx", "safetensors") and path.is_dir():
        metadata = parse_mlx_dir(path)

    if metadata:
        entry["metadata"] = metadata
    return entry


def discover(root: Path) -> list[dict[str, Any]]:
    entries: list[dict[str, Any]] = []
    if not root.exists():
        print(f"warning: models root does not exist: {root}", file=sys.stderr)
        return entries

    try:
        top_level = sorted(os.scandir(root), key=lambda item: item.name)
    except OSError as exc:
        print(f"warning: cannot list {root}: {exc}", file=sys.stderr)
        return entries

    for org_entry in top_level:
        if org_entry.name.startswith("."):
            continue
        org_path = Path(org_entry.path)
        try:
            if org_entry.is_dir(follow_symlinks=False):
                # Org directory -> its children are the model entries.
                try:
                    model_entries = sorted(
                        os.scandir(org_path), key=lambda item: item.name
                    )
                except OSError as exc:
                    print(f"warning: cannot list {org_path}: {exc}", file=sys.stderr)
                    continue
                for model_entry in model_entries:
                    if model_entry.name.startswith("."):
                        continue
                    try:
                        entries.append(
                            build_entry(Path(model_entry.path), org_entry.name)
                        )
                    except OSError as exc:
                        print(
                            f"warning: skipping {model_entry.path}: {exc}",
                            file=sys.stderr,
                        )
            elif org_entry.is_file(follow_symlinks=False):
                # A loose file directly under the root is a model entry too.
                entries.append(build_entry(org_path, None))
        except OSError as exc:
            print(f"warning: skipping {org_path}: {exc}", file=sys.stderr)

    entries.sort(key=lambda item: (item["path"].lower(), item["name"].lower()))
    return entries


def main() -> None:
    models = discover(MODELS_ROOT)
    inventory = {
        "generated_at": datetime.now(timezone.utc).isoformat(timespec="seconds"),
        "total_models": len(models),
        "total_size_bytes": sum(model["size"] for model in models),
        "models": models,
    }

    OUTPUT_PATH.parent.mkdir(parents=True, exist_ok=True)
    with OUTPUT_PATH.open("w", encoding="utf-8") as handle:
        json.dump(inventory, handle, indent=2, ensure_ascii=False)
        handle.write("\n")

    print(f"Wrote {OUTPUT_PATH}")
    print(f"  models: {inventory['total_models']}")
    print(f"  total size: {human_size(inventory['total_size_bytes'])} "
          f"({inventory['total_size_bytes']} bytes)")


if __name__ == "__main__":
    main()
