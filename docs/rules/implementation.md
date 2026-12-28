---
id: cordel-implementation
scope:
  - src/**
  - Cargo.toml
tags: [rust, style]
priority: soft
status: active
rationale: implementation rules from design section 17
---

Implementation rules for the cordel CLI itself.

| topic | rule |
|---|---|
| language | code and CLI output are English, docs are PT-BR |
| nesting | never nested: at most 2 indent levels, early returns |
| coverage | 95 percent gate with cargo llvm-cov |
