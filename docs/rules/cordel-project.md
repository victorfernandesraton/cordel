---
id: cordel-docs-conventions
scope:
  - docs/**
  - "!docs/rules/**"
tags: [docs, design]
priority: hard
status: active
rationale: design decisions must stay canonical in docs/design.md
---

Design decisions are canonical in docs/design.md and change there first.

## Decision table

| decision | rule |
|---|---|
| change design | update docs/design.md before any code |
| naming | curu was renamed to cordel mid-design |
| license | GPL-3.0-or-later, 100% free |

```mermaid
flowchart LR
    A[design.md] --> B[code]
    B --> C[README]
```
