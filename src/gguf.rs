//! Minimal GGUF header reader.
//!
//! SimpleStudio only needs one piece of metadata before it starts an engine:
//! `general.architecture`. llama.cpp rejects unsupported architectures at load
//! time, but that failure is late and generic. Reading the header up front lets
//! the model picker explain the problem before a process is ever spawned.
//!
//! The full GGUF format is much larger than this module. We parse the header,
//! walk the metadata key/value table, and skip every value we do not need. All
//! integers are little-endian.

use anyhow::{anyhow, bail, Context, Result};
use std::{
    fs::File,
    io::{BufReader, Read},
    path::Path,
};

const MAGIC: &[u8; 4] = b"GGUF";
const MAX_METADATA: u64 = 100_000;
const MAX_KEY_BYTES: u64 = 1024 * 1024;
/// Value type 8 is a string; everything else is skipped or recursed into.
const TYPE_STRING: u32 = 8;
const MAX_DEPTH: u32 = 8;
const MAX_ARRAY_ITEMS: u64 = 1_000_000;

/// Return `general.architecture` from a GGUF file, or `None` when the header
/// has no such key.
pub fn read_architecture(path: &Path) -> Result<Option<String>> {
    let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut reader = BufReader::new(file);
    read_architecture_from(&mut reader)
        .with_context(|| format!("reading GGUF header from {}", path.display()))
}

fn read_architecture_from<R: Read>(reader: &mut R) -> Result<Option<String>> {
    let mut magic = [0u8; 4];
    reader.read_exact(&mut magic).context("reading magic")?;
    if &magic != MAGIC {
        bail!("not a GGUF file (magic is not GGUF)");
    }
    let _version = read_u32(reader).context("reading version")?;
    let _tensor_count = read_u64(reader).context("reading tensor count")?;
    let metadata_count = read_u64(reader).context("reading metadata count")?;
    if metadata_count > MAX_METADATA {
        bail!("GGUF metadata count {metadata_count} exceeds {MAX_METADATA}");
    }

    for _ in 0..metadata_count {
        let key = read_key(reader)?;
        let value_type = read_u32(reader).context("reading value type")?;
        if key == "general.architecture" {
            if value_type != TYPE_STRING {
                bail!("general.architecture is not a string");
            }
            return read_string(reader).map(Some);
        }
        skip_value(reader, value_type, 0)?;
    }
    Ok(None)
}

fn read_key<R: Read>(reader: &mut R) -> Result<String> {
    let len = read_u64(reader).context("reading key length")?;
    if len > MAX_KEY_BYTES {
        bail!("GGUF metadata key is too long ({len} bytes)");
    }
    let mut bytes = vec![0u8; len as usize];
    reader.read_exact(&mut bytes).context("reading key")?;
    String::from_utf8(bytes).map_err(|err| anyhow!("GGUF metadata key is not UTF-8: {err}"))
}

fn read_string<R: Read>(reader: &mut R) -> Result<String> {
    let len = read_u64(reader).context("reading string length")?;
    if len > MAX_KEY_BYTES {
        bail!("GGUF string is too long ({len} bytes)");
    }
    let mut bytes = vec![0u8; len as usize];
    reader.read_exact(&mut bytes).context("reading string")?;
    String::from_utf8(bytes).map_err(|err| anyhow!("GGUF string is not UTF-8: {err}"))
}

fn skip_value<R: Read>(reader: &mut R, value_type: u32, depth: u32) -> Result<()> {
    if depth > MAX_DEPTH {
        bail!("GGUF value nesting is too deep");
    }
    match value_type {
        0 | 1 | 7 => skip_bytes(reader, 1),
        2 | 3 => skip_bytes(reader, 2),
        4..=6 => skip_bytes(reader, 4),
        10..=12 => skip_bytes(reader, 8),
        8 => {
            read_string(reader)?;
            Ok(())
        }
        9 => {
            let item_type = read_u32(reader).context("reading array item type")?;
            let count = read_u64(reader).context("reading array length")?;
            if count > MAX_ARRAY_ITEMS {
                bail!("GGUF array length {count} exceeds {MAX_ARRAY_ITEMS}");
            }
            for _ in 0..count {
                skip_value(reader, item_type, depth + 1)?;
            }
            Ok(())
        }
        other => bail!("unknown GGUF value type {other}"),
    }
}

fn skip_bytes<R: Read>(reader: &mut R, count: u64) -> Result<()> {
    let copied = std::io::copy(&mut reader.take(count), &mut std::io::sink())
        .context("skipping GGUF value")?;
    if copied != count {
        bail!("unexpected end of GGUF file");
    }
    Ok(())
}

fn read_u32<R: Read>(reader: &mut R) -> Result<u32> {
    let mut bytes = [0u8; 4];
    reader.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

fn read_u64<R: Read>(reader: &mut R) -> Result<u64> {
    let mut bytes = [0u8; 8];
    reader.read_exact(&mut bytes)?;
    Ok(u64::from_le_bytes(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    enum Value {
        String(&'static str),
        Array(Vec<u32>),
    }

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "simplestudio-gguf-{}-{name}.gguf",
            std::process::id()
        ))
    }

    fn push_key(bytes: &mut Vec<u8>, key: &str) {
        bytes.extend((key.len() as u64).to_le_bytes());
        bytes.extend(key.as_bytes());
    }

    fn push_string(bytes: &mut Vec<u8>, value: &str) {
        bytes.extend((value.len() as u64).to_le_bytes());
        bytes.extend(value.as_bytes());
    }

    fn write_gguf(path: &Path, entries: &[(&str, Value)]) {
        let mut bytes = Vec::new();
        bytes.extend(MAGIC);
        bytes.extend(3u32.to_le_bytes());
        bytes.extend(0u64.to_le_bytes());
        bytes.extend((entries.len() as u64).to_le_bytes());
        for (key, value) in entries {
            push_key(&mut bytes, key);
            match value {
                Value::String(text) => {
                    bytes.extend(TYPE_STRING.to_le_bytes());
                    push_string(&mut bytes, text);
                }
                Value::Array(items) => {
                    bytes.extend(9u32.to_le_bytes());
                    bytes.extend(4u32.to_le_bytes());
                    bytes.extend((items.len() as u64).to_le_bytes());
                    for item in items {
                        bytes.extend(item.to_le_bytes());
                    }
                }
            }
        }
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn reads_general_architecture_from_a_minimal_header() {
        let path = temp_path("arch");
        write_gguf(
            &path,
            &[
                ("general.name", Value::String("demo")),
                ("general.architecture", Value::String("llama")),
            ],
        );
        assert_eq!(read_architecture(&path).unwrap().as_deref(), Some("llama"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn skips_array_metadata_before_architecture() {
        let path = temp_path("array");
        write_gguf(
            &path,
            &[
                ("tokenizer.ggml.tokens", Value::Array(vec![1, 2, 3])),
                ("general.architecture", Value::String("qwen2")),
            ],
        );
        assert_eq!(read_architecture(&path).unwrap().as_deref(), Some("qwen2"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn rejects_a_non_gguf_file() {
        let path = temp_path("bogus");
        std::fs::write(&path, b"not a gguf header").unwrap();
        let err = read_architecture(&path).unwrap_err().to_string();
        assert!(err.contains("GGUF"), "{err}");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn rejects_an_unbounded_array_length() {
        let path = temp_path("array-bomb");
        let mut bytes = Vec::new();
        bytes.extend(MAGIC);
        bytes.extend(3u32.to_le_bytes());
        bytes.extend(0u64.to_le_bytes());
        bytes.extend(1u64.to_le_bytes());
        push_key(&mut bytes, "tokenizer.ggml.tokens");
        bytes.extend(9u32.to_le_bytes());
        bytes.extend(4u32.to_le_bytes());
        bytes.extend(1_000_001u64.to_le_bytes());
        std::fs::write(&path, bytes).unwrap();

        let err = format!("{:#}", read_architecture(&path).unwrap_err());
        assert!(err.contains("array length"), "{err}");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn reports_a_header_without_architecture() {
        let path = temp_path("none");
        write_gguf(&path, &[("general.name", Value::String("demo"))]);
        assert_eq!(read_architecture(&path).unwrap(), None);
        let _ = std::fs::remove_file(path);
    }
}
