//! `cordel embed` — local, offline embeddings stored in the DuckDB index.
//!
//! No external API by contract (design section 18). Default backend is a
//! deterministic feature-hashing vector (256 dims); an ONNX model backend
//! may replace the computation later without changing storage or search.

use crate::cli::EmbedArgs;
use crate::config;
use crate::err::CordelError;
use crate::index;

/// Embedding dimension of the default backend.
pub const DIM: usize = 256;
/// Model identifier of the default backend.
pub const DEFAULT_MODEL: &str = "hashing-256";

/// FNV-1a 64-bit (stable across processes and runs).
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Deterministic feature-hashing embedding: token hashes vote for
/// dimensions with +/-1 sign, then L2 normalization.
pub fn hashing_vector(text: &str) -> Vec<f32> {
    let mut vector = vec![0.0_f32; DIM];
    for word in text
        .to_ascii_lowercase()
        .split(|c: char| !c.is_alphanumeric())
    {
        if word.is_empty() {
            continue;
        }
        let hash = fnv1a(word.as_bytes());
        let index = (hash % DIM as u64) as usize;
        let sign = if hash & (1 << 63) == 0 { 1.0 } else { -1.0 };
        vector[index] += sign;
    }
    normalize(vector)
}

fn normalize(mut vector: Vec<f32>) -> Vec<f32> {
    let norm: f32 = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
    if norm > 0.0 {
        for value in &mut vector {
            *value /= norm;
        }
    }
    vector
}

/// Cosine similarity of two vectors (0.0 when lengths differ or zero norm).
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() {
        return 0.0;
    }
    let dot: f32 = a.iter().zip(b.iter()).map(|(x, y)| x * y).sum();
    dot
}

/// Validate the requested embedding backend name.
pub fn validate_model(model: &str) -> Result<String, CordelError> {
    if model == DEFAULT_MODEL {
        return Ok(model.to_string());
    }
    Err(CordelError::Index(format!(
        "unknown embedding model `{model}` (available: {DEFAULT_MODEL})"
    )))
}

/// Run the embed command.
pub fn run(args: &EmbedArgs) -> Result<(), CordelError> {
    let config = config::load()?;
    if !config.index_path.is_file() {
        return Err(CordelError::IndexMissing);
    }
    let model = validate_model(args.model.as_deref().unwrap_or(DEFAULT_MODEL))?;
    let connection = index::open(&config.index_path)?;
    let rules = index::load_rules(&connection, true)?;
    let mut embedded = 0usize;
    for rule in &rules {
        let text = format!("{} {} {}", rule.id, rule.tags.join(" "), rule.body);
        let vector = hashing_vector(&text);
        index::store_embedding(&connection, &rule.id, &model, DIM, &vector)?;
        embedded += 1;
    }
    println!("embed complete: {embedded} rule(s) vectorized with {model} (local, offline)");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vector_is_deterministic() {
        let first = hashing_vector("auth export rule");
        let second = hashing_vector("auth export rule");
        assert_eq!(first, second);
    }

    #[test]
    fn vector_is_normalized() {
        let vector = hashing_vector("hello world");
        let norm: f32 = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-5, "norm={norm}");
    }

    #[test]
    fn similar_texts_share_direction() {
        let a = hashing_vector("auth export permissions admin allow");
        let b = hashing_vector("auth export permissions admin deny");
        let unrelated = hashing_vector("frontend css styling colors");
        assert!(cosine(&a, &b) > cosine(&a, &unrelated));
    }

    #[test]
    fn cosine_of_same_vector_is_one() {
        let vector = hashing_vector("some rule body");
        assert!((cosine(&vector, &vector) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn cosine_of_different_lengths_is_zero() {
        assert_eq!(cosine(&[1.0, 2.0], &[1.0, 2.0, 3.0]), 0.0);
    }

    #[test]
    fn empty_text_gives_zero_vector() {
        let vector = hashing_vector("... !!!");
        assert!(vector.iter().all(|value| *value == 0.0));
    }

    #[test]
    fn reject_unknown_model() {
        let error = validate_model("bogus-model").expect_err("must fail");
        assert!(error.to_string().contains("unknown embedding model"));
        assert_eq!(validate_model(DEFAULT_MODEL).expect("valid"), DEFAULT_MODEL);
    }
}
