//! Distribution regression guards.
//!
//! Regression target: `libduckdb-sys` >= 1.20001 changed its default
//! features to `download-lib`, which links a prebuilt `libduckdb.so`
//! dynamically. Tests and `cargo run` pass (the .so is reachable in the
//! build directory), but `cargo install` produces a binary that fails at
//! runtime with "libduckdb.so: cannot open shared object file".
//!
//! The guards below assert the contract at the right layers:
//! 1. Cargo.toml must declare static bundling (runs everywhere);
//! 2. the built binary must resolve every shared library from system
//!    paths and must NOT carry a dynamic libduckdb dependency (Linux).

use std::process::Command;

#[test]
fn cargo_toml_declares_static_bundling() {
    let manifest = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))
        .expect("Cargo.toml readable");
    let parsed: toml::Value = toml::from_str(&manifest).expect("valid toml");
    let duckdb = parsed
        .get("dependencies")
        .and_then(|deps| deps.get("duckdb"))
        .and_then(toml::Value::as_table)
        .expect("duckdb declared as dependency table");

    let features = duckdb
        .get("features")
        .and_then(toml::Value::as_array)
        .expect("duckdb features array");
    assert!(
        features
            .iter()
            .any(|feature| feature.as_str() == Some("bundled")),
        "duckdb must declare the `bundled` feature: without it the default \
         `download-lib` links libduckdb.so dynamically and the installed CLI \
         fails with 'libduckdb.so: cannot open shared object file'"
    );

    let default_features = duckdb
        .get("default-features")
        .and_then(toml::Value::as_bool)
        .unwrap_or(true);
    assert!(
        !default_features,
        "duckdb default-features must be disabled: libduckdb-sys defaults pull \
         `download-lib` (dynamic .so) back in even with bundled enabled"
    );
}

/// The shipped binary must be self-contained: every shared library it
/// links must be a standard system library — never `libduckdb.so`.
#[cfg(target_os = "linux")]
#[test]
fn installed_binary_is_self_contained() {
    let binary = env!("CARGO_BIN_EXE_cordel");
    let output = Command::new("ldd")
        .arg(binary)
        .output()
        .expect("ldd must exist on linux CI/dev environments");
    let report = String::from_utf8_lossy(&output.stdout);

    for line in report.lines() {
        assert!(
            !line.contains("not found"),
            "unresolved shared library in the built CLI: {line}"
        );
    }
    assert!(
        !report.to_ascii_lowercase().contains("duckdb"),
        "the built CLI depends on a dynamic libduckdb — DuckDB must be \
         statically bundled (Cargo.toml: duckdb features += bundled). \
         ldd report:\n{report}"
    );
}
