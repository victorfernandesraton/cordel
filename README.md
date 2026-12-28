# cordel

CLI em Rust que permite a agentes de IA ler e gerenciar o acervo normativo de um projeto — regras, convenções e tabelas de decisão que hoje vivem em arquivos `.md` — através de um índice embutido (DuckDB) com **injeção seletiva por escopo**. O objetivo é eliminar o desperdício de tokens do modelo atual, em que todo `.md` é despejado inteiro no contexto a cada sessão.

> Cordel — a literatura técnica do seu projeto: regras, convenções e diagramas em versos estruturados que agentes leem sem desperdiçar contexto.

## Como funciona

```mermaid
flowchart LR
    A["docs/rules/*.md<br/>(fonte, versionada no Git)"] -->|"cordel rebuild<br/>parse frontmatter + tabelas"| B["Índice DuckDB<br/>(derivado, gitignored)"]
    B -->|"cordel context<br/>&lt;task&gt; --path X"| C["Injeção compacta<br/>só regras aplicáveis"]
    C --> D["prompt do agente<br/>economia de 80-95%"]
```

Princípio central: **os `.md` nunca são apagados**. Eles continuam sendo a fonte da verdade, versionada no Git e editável por humanos. O cordel *interfacia* a escrita e a gestão deles; o índice é derivado e descartável, reconstruído por comando.

## Tecnologias

- **Linguagem**: Rust (crate `cordel-cli`, binário `cordel`)
- **CLI**: `clap`
- **Matching de escopo**: `globset` (do ripgrep), semântica gitignore-style
- **Índice**: DuckDB (crate `duckdb`)
- **Parse de Markdown**: `pulldown-cmark` (extensão de tabelas)
- **Medição de tokens**: `tiktoken-rs` (heurística `~chars/4` como fallback)

## Status

MVP implementado em Rust: `rebuild`, `context` (`--budget`/`--measure`/`--explain`/`--format`), `lint` e `count` funcionais, com 98 testes e gate de cobertura de 95% (`cargo llvm-cov`). O design completo — e o roadmap pós-MVP (`import`, `mirror`, `propose`, `list`, `search`, `stats`, `doctor`, `dupes`, `stale`) — está em [`docs/design.md`](docs/design.md), a partir da conversa de concepção.

## Uso (projetado)

```bash
# antes de qualquer tarefa, o agente consulta o acervo aplicável
cordel context "adicionar endpoint export" --path src/api/reports/export.py

# reconstrói o índice a partir dos .md
cordel rebuild

# valida config e regras (escopos órfãos, vazios, absolutos)
cordel lint --config

# mede tokens da injeção vs baseline
cordel context "<task>" --measure
```

## Licença

[GPL-3.0-or-later](LICENSE) — 100% free, sem tier pago. A fonte da decisão está em [`docs/design.md`](docs/design.md) (seção 15).
