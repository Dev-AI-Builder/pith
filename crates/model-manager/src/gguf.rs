//! Pure-Rust, bounds-checked GGUF v2/v3 header and metadata parser.
//!
//! Safely reads model metadata without loading tensor weights into RAM.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use pith_common::{ErrorCode, PithError, Result};
use serde::{Deserialize, Serialize};

const GGUF_MAGIC: &[u8; 4] = b"GGUF";
const MAX_STRING_BYTES: usize = 2 * 1024 * 1024; // 2 MiB guard against malformed files
const MAX_ARRAY_ITEMS: u64 = 512_000;
const MAX_METADATA_KV: u64 = 8_192;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GgufInfo {
    pub version: u32,
    pub tensor_count: u64,
    pub kv_count: u64,
    pub file_size_bytes: u64,
    pub architecture: Option<String>,
    pub model_name: Option<String>,
    pub context_length: Option<u32>,
    pub block_count: Option<u32>,
    pub embedding_length: Option<u32>,
    pub head_count_kv: Option<u32>,
    pub quantization: Option<String>,
    pub chat_template: Option<String>,
}

/// Parses a GGUF v2/v3 file header and metadata key-value pairs safely.
pub fn parse_gguf_file(path: &Path) -> Result<GgufInfo> {
    let file = File::open(path).map_err(|e| {
        PithError::new(
            ErrorCode::ModelNotFound,
            format!("cannot open GGUF file '{}': {e}", path.display()),
        )
    })?;
    let file_size_bytes = file
        .metadata()
        .map_err(|e| PithError::new(ErrorCode::ModelLoadFailed, format!("stat failed: {e}")))?
        .len();

    let mut reader = BufReader::new(file);
    parse_gguf_reader(&mut reader, file_size_bytes)
}

/// Parses GGUF metadata from any `Read` source with strict allocation limits.
pub fn parse_gguf_reader<R: Read>(reader: &mut R, file_size_bytes: u64) -> Result<GgufInfo> {
    let mut magic = [0u8; 4];
    read_exact_gguf(reader, &mut magic, "magic header")?;
    if &magic != GGUF_MAGIC {
        return Err(PithError::new(
            ErrorCode::ModelLoadFailed,
            "invalid GGUF file: missing 'GGUF' magic bytes",
        )
        .with_hint("ensure the file is a valid GGUF v2 or v3 model artifact"));
    }

    let version = read_u32(reader)?;
    if version != 2 && version != 3 {
        return Err(PithError::new(
            ErrorCode::ModelLoadFailed,
            format!("unsupported GGUF version {version} (expected 2 or 3)"),
        ));
    }

    let tensor_count = read_u64(reader)?;
    let kv_count = read_u64(reader)?;
    if kv_count > MAX_METADATA_KV {
        return Err(PithError::new(
            ErrorCode::ModelLoadFailed,
            format!("GGUF metadata entry count {kv_count} exceeds safety limit"),
        ));
    }

    let mut strings: BTreeMap<String, String> = BTreeMap::new();
    let mut ints: BTreeMap<String, u64> = BTreeMap::new();

    for _ in 0..kv_count {
        let key = read_string(reader)?;
        let val_type = read_u32(reader)?;
        match val_type {
            8 => {
                // STRING
                let v = read_string(reader)?;
                if is_interesting_string_key(&key) {
                    strings.insert(key, v);
                }
            }
            4 => {
                let v = u64::from(read_u32(reader)?);
                if is_interesting_int_key(&key) {
                    ints.insert(key, v);
                }
            }
            5 => {
                let v = read_i32(reader)?;
                if v >= 0 && is_interesting_int_key(&key) {
                    ints.insert(key, v as u64);
                }
            }
            10 => {
                let v = read_u64(reader)?;
                if is_interesting_int_key(&key) {
                    ints.insert(key, v);
                }
            }
            other => skip_value(reader, other)?,
        }
    }

    let architecture = strings.get("general.architecture").cloned();
    let model_name = strings.get("general.name").cloned();
    let chat_template = strings.get("tokenizer.chat_template").cloned();
    let quantization = ints
        .get("general.file_type")
        .map(|ft| file_type_label(*ft).to_string());

    let arch_prefix = architecture.as_deref().unwrap_or("");
    let context_length = lookup_arch_u32(&ints, arch_prefix, "context_length");
    let block_count = lookup_arch_u32(&ints, arch_prefix, "block_count");
    let embedding_length = lookup_arch_u32(&ints, arch_prefix, "embedding_length");
    let head_count_kv = lookup_arch_u32(&ints, arch_prefix, "attention.head_count_kv");

    Ok(GgufInfo {
        version,
        tensor_count,
        kv_count,
        file_size_bytes,
        architecture,
        model_name,
        context_length,
        block_count,
        embedding_length,
        head_count_kv,
        quantization,
        chat_template,
    })
}

fn is_interesting_string_key(key: &str) -> bool {
    matches!(
        key,
        "general.architecture" | "general.name" | "tokenizer.chat_template"
    )
}

fn is_interesting_int_key(key: &str) -> bool {
    key == "general.file_type"
        || key.ends_with(".context_length")
        || key.ends_with(".block_count")
        || key.ends_with(".embedding_length")
        || key.ends_with(".attention.head_count_kv")
}

fn lookup_arch_u32(ints: &BTreeMap<String, u64>, arch: &str, suffix: &str) -> Option<u32> {
    if !arch.is_empty() {
        if let Some(v) = ints.get(&format!("{arch}.{suffix}")) {
            return u32::try_from(*v).ok();
        }
    }
    let needle = format!(".{suffix}");
    ints.iter()
        .find(|(k, _)| k.ends_with(&needle))
        .and_then(|(_, v)| u32::try_from(*v).ok())
}

fn file_type_label(ft: u64) -> &'static str {
    match ft {
        0 => "F32",
        1 => "F16",
        2 => "Q4_0",
        3 => "Q4_1",
        7 => "Q8_0",
        8 => "Q5_0",
        9 => "Q5_1",
        10 => "Q2_K",
        11 => "Q3_K_S",
        12 => "Q3_K_M",
        13 => "Q3_K_L",
        14 => "Q4_K_S",
        15 => "Q4_K_M",
        16 => "Q5_K_S",
        17 => "Q5_K_M",
        18 => "Q6_K",
        19 => "IQ2_XXS",
        20 => "IQ2_XS",
        _ => "UNKNOWN",
    }
}

fn skip_value<R: Read>(reader: &mut R, val_type: u32) -> Result<()> {
    match val_type {
        0 | 1 | 7 => skip_bytes(reader, 1), // u8, i8, bool
        2 | 3 => skip_bytes(reader, 2),     // u16, i16
        4..=6 => skip_bytes(reader, 4),     // u32, i32, f32
        8 => {
            let _ = read_string(reader)?;
            Ok(())
        }
        9 => {
            let elem_type = read_u32(reader)?;
            let count = read_u64(reader)?;
            if count > MAX_ARRAY_ITEMS {
                return Err(PithError::new(
                    ErrorCode::ModelLoadFailed,
                    format!("GGUF array length {count} exceeds safety limit"),
                ));
            }
            for _ in 0..count {
                skip_value(reader, elem_type)?;
            }
            Ok(())
        }
        10..=12 => skip_bytes(reader, 8), // u64, i64, f64
        other => Err(PithError::new(
            ErrorCode::ModelLoadFailed,
            format!("unknown GGUF metadata value type {other}"),
        )),
    }
}

fn read_string<R: Read>(reader: &mut R) -> Result<String> {
    let len = read_u64(reader)?;
    let len_usize = usize::try_from(len)
        .map_err(|_| PithError::new(ErrorCode::ModelLoadFailed, "GGUF string length overflow"))?;
    if len_usize > MAX_STRING_BYTES {
        return Err(PithError::new(
            ErrorCode::ModelLoadFailed,
            format!("GGUF string length {len_usize} exceeds safety limit"),
        ));
    }
    let mut buf = vec![0u8; len_usize];
    read_exact_gguf(reader, &mut buf, "string payload")?;
    String::from_utf8(buf).map_err(|_| {
        PithError::new(
            ErrorCode::ModelLoadFailed,
            "GGUF metadata string is not valid UTF-8",
        )
    })
}

fn skip_bytes<R: Read>(reader: &mut R, n: u64) -> Result<()> {
    let mut limited = reader.take(n);
    let copied = std::io::copy(&mut limited, &mut std::io::sink()).map_err(|e| {
        PithError::new(
            ErrorCode::ModelLoadFailed,
            format!("truncated GGUF field: {e}"),
        )
    })?;
    if copied != n {
        return Err(PithError::new(
            ErrorCode::ModelLoadFailed,
            "unexpected EOF while skipping GGUF metadata",
        ));
    }
    Ok(())
}

fn read_u32<R: Read>(reader: &mut R) -> Result<u32> {
    let mut buf = [0u8; 4];
    read_exact_gguf(reader, &mut buf, "u32")?;
    Ok(u32::from_le_bytes(buf))
}

fn read_i32<R: Read>(reader: &mut R) -> Result<i32> {
    let mut buf = [0u8; 4];
    read_exact_gguf(reader, &mut buf, "i32")?;
    Ok(i32::from_le_bytes(buf))
}

fn read_u64<R: Read>(reader: &mut R) -> Result<u64> {
    let mut buf = [0u8; 8];
    read_exact_gguf(reader, &mut buf, "u64")?;
    Ok(u64::from_le_bytes(buf))
}

fn read_exact_gguf<R: Read>(reader: &mut R, buf: &mut [u8], label: &str) -> Result<()> {
    reader.read_exact(buf).map_err(|e| {
        PithError::new(
            ErrorCode::ModelLoadFailed,
            format!("truncated GGUF {label}: {e}"),
        )
    })
}
