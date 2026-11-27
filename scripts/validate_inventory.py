#!/usr/bin/env python3
"""Validate the generated inventory against the real files on disk (Phase 3–4)."""
import json
import sys
from pathlib import Path

inv = json.loads(Path("artifacts/models-inventory.json").read_text())
assert inv["total_models"] == len(inv["models"]), "total_models must equal len(models)"
assert inv["total_size_bytes"] == sum(m["size"] for m in inv["models"]), "total_size_bytes must equal the sum of model sizes"

gguf_entries = []
ok = 0
for m in inv["models"]:
    p = Path(m["path"])
    assert p.exists(), f"missing model path: {p}"
    assert m["name"] and m["format"] in {"gguf", "mlx", "safetensors", "other"}
    assert m["size"] >= 0
    if m["format"] == "gguf":
        gguf_entries.append(m)
        meta = m.get("metadata")
        assert isinstance(meta, dict) and meta, f"gguf entry {m['name']} has no metadata"
        for f in meta.get("files", []):
            fp = p / f["file"] if p.is_dir() else p
            assert fp.exists(), f"missing gguf file {fp}"
            assert fp.stat().st_size == f["size"], f"size mismatch for {fp}"
        ok += 1

print(f"models={inv['total_models']} gguf={len(gguf_entries)} validated-on-disk")
for m in gguf_entries:
    print(f"  [gguf] {m['name']}: {m['size_human']} ({m['metadata']['architecture']}, file_type={m['metadata'].get('file_type_name')})")
print("INVENTORY VALIDATION: OK")
sys.exit(0)
