pub mod gguf;

use std::io::Read;
use std::path::{Path, PathBuf};

use chrono::Utc;
use pith_common::config::validate_path_within;
use pith_common::{ErrorCode, ModelId, PithError, Result};
use pith_storage::{Database, ModelRecord};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use gguf::{parse_gguf_file, parse_gguf_reader, GgufInfo};

/// Parsed metadata for a local GGUF model artifact.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelMetadata {
    pub id: ModelId,
    pub name: String,
    pub file_path: PathBuf,
    pub sha256: Option<String>,
    pub size_bytes: u64,
    pub architecture: Option<String>,
    pub quantization: Option<String>,
    pub context_length: Option<u32>,
    pub chat_template: Option<String>,
}

/// Memory footprint estimate for loading a GGUF model with a given context size.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryEstimate {
    pub weights_bytes: u64,
    pub kv_cache_bytes: u64,
    pub runtime_overhead_bytes: u64,
    pub total_bytes: u64,
    pub fits_available_ram: Option<bool>,
}

/// Estimates memory needed for weights, KV cache, and runtime buffers.
pub fn estimate_memory(
    gguf: &GgufInfo,
    context_length: u32,
    kv_bytes_per_elem: f64,
    available_ram_bytes: Option<u64>,
) -> MemoryEstimate {
    let weights_bytes = gguf.file_size_bytes;
    let layers = u64::from(gguf.block_count.unwrap_or(32));
    let emb = u64::from(gguf.embedding_length.unwrap_or(2048));
    let kv_heads = u64::from(gguf.head_count_kv.unwrap_or(8));
    // Approximate per-token KV size: 2 (K+V) * layers * (emb / 4 minimum head dim scaling)
    let kv_dim = (emb.min(kv_heads.saturating_mul(128))).max(256);
    let raw_kv = 2.0 * layers as f64 * u64::from(context_length) as f64 * kv_dim as f64;
    let kv_cache_bytes = (raw_kv * kv_bytes_per_elem.max(0.5)).round() as u64;
    let runtime_overhead_bytes = (weights_bytes / 10).max(256 * 1024 * 1024);
    let total_bytes = weights_bytes
        .saturating_add(kv_cache_bytes)
        .saturating_add(runtime_overhead_bytes);
    let fits_available_ram = available_ram_bytes.map(|avail| avail >= total_bytes);

    MemoryEstimate {
        weights_bytes,
        kv_cache_bytes,
        runtime_overhead_bytes,
        total_bytes,
        fits_available_ram,
    }
}

/// Computes the hex-encoded SHA-256 digest of a local file without loading it all into RAM.
pub fn compute_file_sha256(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path).map_err(|e| {
        PithError::new(
            ErrorCode::ModelNotFound,
            format!("failed to open '{}' for hashing: {e}", path.display()),
        )
    })?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| {
            PithError::new(
                ErrorCode::ModelLoadFailed,
                format!("failed reading '{}' for hashing: {e}", path.display()),
            )
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Resolves a model filename strictly inside `models_dir`, preventing path traversal.
pub fn resolve_model_path(models_dir: &Path, relative_or_child: &Path) -> Result<PathBuf> {
    validate_path_within(models_dir, relative_or_child)
}

/// Validates a local GGUF file, parses its metadata, computes SHA-256, and stores it in SQLite.
pub async fn import_local_model(
    db: &Database,
    file_path: &Path,
    display_name: Option<String>,
) -> Result<ModelRecord> {
    if !file_path.exists() {
        return Err(PithError::new(
            ErrorCode::ModelNotFound,
            format!("model file does not exist: '{}'", file_path.display()),
        ));
    }

    let canon = file_path.canonicalize().map_err(|e| {
        PithError::new(
            ErrorCode::ModelLoadFailed,
            format!("failed to resolve model path: {e}"),
        )
    })?;

    let gguf = parse_gguf_file(&canon)?;
    let sha256 = compute_file_sha256(&canon)?;
    let now = Utc::now().to_rfc3339();
    let fallback_name = canon
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("local-model")
        .to_string();

    let record = ModelRecord {
        id: ModelId::new().to_string(),
        name: display_name.or(gguf.model_name).unwrap_or(fallback_name),
        file_path: canon.to_string_lossy().to_string(),
        sha256: Some(sha256),
        size_bytes: i64::try_from(gguf.file_size_bytes).unwrap_or(i64::MAX),
        architecture: gguf.architecture,
        quantization: gguf.quantization,
        context_length: gguf.context_length.map(i64::from),
        chat_template: gguf.chat_template,
        status: "ready".to_string(),
        created_at: now.clone(),
        updated_at: now,
    };

    db.insert_model(&record).await?;
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;

    fn build_minimal_gguf(arch: &str, name: &str, file_type: u32, ctx: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let push_str = |buf: &mut Vec<u8>, s: &str| {
            buf.extend_from_slice(&(s.len() as u64).to_le_bytes());
            buf.extend_from_slice(s.as_bytes());
        };
        out.extend_from_slice(b"GGUF");
        out.extend_from_slice(&3u32.to_le_bytes()); // version 3
        out.extend_from_slice(&0u64.to_le_bytes()); // tensor count
        out.extend_from_slice(&5u64.to_le_bytes()); // kv count

        push_str(&mut out, "general.architecture");
        out.extend_from_slice(&8u32.to_le_bytes());
        push_str(&mut out, arch);

        push_str(&mut out, "general.name");
        out.extend_from_slice(&8u32.to_le_bytes());
        push_str(&mut out, name);

        push_str(&mut out, "general.file_type");
        out.extend_from_slice(&4u32.to_le_bytes());
        out.extend_from_slice(&file_type.to_le_bytes());

        push_str(&mut out, &format!("{arch}.context_length"));
        out.extend_from_slice(&4u32.to_le_bytes());
        out.extend_from_slice(&ctx.to_le_bytes());

        push_str(&mut out, "tokenizer.chat_template");
        out.extend_from_slice(&8u32.to_le_bytes());
        push_str(
            &mut out,
            "{% for m in messages %}{{ m.content }}{% endfor %}",
        );

        out
    }

    #[test]
    fn resolve_model_path_rejects_traversal() {
        let base = Path::new("/tmp/pith-models-test");
        assert!(resolve_model_path(base, Path::new("qwen/model.gguf")).is_ok());
        assert!(resolve_model_path(base, Path::new("../outside.gguf")).is_err());
    }

    #[test]
    fn parses_gguf_metadata_and_estimates_memory() {
        let bytes = build_minimal_gguf("llama", "TinyTest", 15, 4096);
        let info = parse_gguf_reader(&mut bytes.as_slice(), bytes.len() as u64).expect("parse");
        assert_eq!(info.version, 3);
        assert_eq!(info.architecture.as_deref(), Some("llama"));
        assert_eq!(info.model_name.as_deref(), Some("TinyTest"));
        assert_eq!(info.quantization.as_deref(), Some("Q4_K_M"));
        assert_eq!(info.context_length, Some(4096));
        assert!(info.chat_template.is_some());

        let est = estimate_memory(&info, 4096, 1.0, Some(8 * 1024 * 1024 * 1024));
        assert_eq!(est.fits_available_ram, Some(true));
        assert!(est.total_bytes > est.weights_bytes);
    }

    #[test]
    fn rejects_invalid_gguf_magic() {
        let bad = b"NOTG\x03\x00\x00\x00";
        let err = parse_gguf_reader(&mut bad.as_slice(), bad.len() as u64).expect_err("bad magic");
        assert_eq!(err.code, ErrorCode::ModelLoadFailed);
    }

    #[tokio::test]
    async fn imports_gguf_into_sqlite_with_sha256() {
        let dir = tempdir().expect("tempdir");
        let model_path = dir.path().join("tiny.gguf");
        let mut f = std::fs::File::create(&model_path).expect("create");
        f.write_all(&build_minimal_gguf("qwen2", "QwenTiny", 7, 2048))
            .expect("write");

        let db = Database::open_in_memory().await.expect("db");
        let rec = import_local_model(&db, &model_path, None)
            .await
            .expect("import");
        assert_eq!(rec.name, "QwenTiny");
        assert_eq!(rec.quantization.as_deref(), Some("Q8_0"));
        assert!(rec.sha256.as_ref().is_some_and(|h| h.len() == 64));
        assert_eq!(db.list_models().await.expect("list").len(), 1);
    }
}
