# AGENTS.md

## O que é este projeto

**cordel** — CLI em Rust para agentes de IA lerem e gerirem o acervo normativo do projeto (regras, convenções, tabelas de decisão em `.md`) via índice DuckDB com injeção seletiva por escopo. Repositório atualmente vazio; todo o design está em [`docs/design.md`](docs/design.md) — **ler antes de implementar qualquer coisa**.

## Princípios inegociáveis (do design)

1. **`.md` é a fonte da verdade**, versionada no Git. O cordel nunca apaga ou substitui `.md` — ele interfacia a escrita e a gestão deles.
2. **Índice é derivado e descartável**: `.cordel/index.duckdb` é gitignored, reconstruído por `cordel rebuild`. Nunca commitar, nunca editar à mão.
3. **Injeção compacta**: saída no formato `col=val` por linha (estilo TSV), nunca JSON cru (2–3× mais caro em tokens).
4. **Tabelas, diagramas e mídia são dados, não texto**: preservar posição (`row_idx`, `col_idx` ou `block_idx`) ao extrair; busca lexical sobre visão derivada; reconstrução/injeção sob demanda.

```mermaid
flowchart LR
    A[".md<br/>fonte (Git)"] -->|rebuild| B["DuckDB<br/>índice (gitignored)"]
    B -->|context --path| C["injeção col=val<br/>só regras aplicáveis"]
```

## Stack (decidida na conversa de design)

- **Rust** — crate `cordel-cli`, binário `cordel`, distribuído via `cargo install cordel`
- `clap` (CLI), `globset` (matching de escopo, do ripgrep), `duckdb` (índice), `pulldown-cmark` (parse de Markdown + tabelas), `tiktoken-rs` (contagem de tokens)
- Estados gerados pelo tool vivem em `.cordel/`; env vars são `CORDEL_*` (ex.: `CORDEL_MODEL`, `CORDEL_WRITE`, `CORDEL_DB`).

## Semântica de escopo (gitignore-style — não improvisar)

- `scope:` no frontmatter é **lista de globs**; sintaxe: `**`, `{a,b}`, `!` (negação).
- Último match vence (como `.gitignore`); negação exclui mesmo após match positivo.
- `scope` só com negativos (`["!src/legacy/**"]`) = aplica em todo lugar menos ali.
- Sem `scope` = aplica sempre. `scope: []` é bug — o lint rejeita.
- Paths são sempre relativos à raiz do repo; absolutos são rejeitados pelo lint.
- Motor: `globset` compilado uma vez no rebuild, padrões gravados na tabela `rule_scope` do DuckDB (não recompilar globs a cada invocação do `context`).

## Frontmatter e config (contratos fixos)

Frontmatter das regras: `id`, `scope` (lista de globs), `tags`, `priority` (`hard`|`soft`), `status` (`active`|`deprecated`|`proposal`), `rationale`.

`config.toml` (`.cordel/config.toml`) — campos de path aceitam string **ou** lista, com globs e `!`:

```toml
[rules]
dirs = ["docs/rules/**/*.md", "!**/draft/**"]   # entradas do índice
ignore = [".git/**"]                             # nunca ler

[context]
default_budget = 2000
infer_roots = ["src/**", "docs/**"]              # paths inferíveis do texto da tarefa
fallback_scopes = []

[tokens]
default_model = "gpt-4o"
```

Precedência em conflito: CLI > frontmatter > config. Config não sobrescreve frontmatter.

## Comandos do MVP e contratos

- `cordel rebuild` — expande `rules.dirs`, parseia frontmatter e tabelas, indexa no DuckDB com hash/mtime por arquivo.
- `cordel context "<task>" [--path X]...` — injeta só regras aplicáveis. `--budget N` é **contrato**: regras `hard` entram sempre (se estourarem o budget, inclui tudo e avisa — **nunca truncar regra hard**); `soft` entra se sobrar espaço. `--budget=0` = ilimitado. `--on-exceed=fail` → exit 3. `--measure` escreve relatório no **stderr**; stdout permanece puro com a injeção.
- `cordel lint [--config]` — valida config, escopos vazios/órfãos/absolutos, campos obrigatórios.
- Pós-MVP: `fmt`, `propose` (escritas em `proposals.jsonl`), `list --scope`, `search`, `stats`, `doctor --tokens`, `stale --check`.

## Convenções do repositório

- Estado gerado em `.cordel/` (`index.duckdb`, `stats.jsonl`, `cache/`) — tudo gitignored. `.jsonl` é append-only.
- Source do acervo normativo em texto diffável (`.md`); nunca Parquet/binário no Git (não diffável).
- Design e decisões ficam em `docs/design.md`; alterar design = atualizar esse arquivo primeiro.

## Diretrizes de implementação (Rust)

- **Idioma**: código e CLI 100% em inglês, sempre (help, erros, labels, doc-comments); documentação do repo em PT-BR.
- **Layout flat**: crate único `cordel-cli` — `main.rs` fino + `lib.rs` (`cli`, `config`, `frontmatter`, `md`, `scope`, `index`, `inject`, `err`); módulo só nasce acima de ~400 linhas. Sem workspace, sem traits antecipadas, **sem async**.
- **Never nested**: guard clauses + early return; máx. 2 níveis de indentação por função — nesting vira helper. Structs flat, sem wrappers "Manager/Service".
- **Erros**: `thiserror` no domínio; exit codes fixos — `0` ok, `1` erro geral, `2` lint falhou, `3` budget excedido. Sem `panic` em path de usuário.
- **Zeroize por critério** (não higiene teatral): `secrecy::SecretString` para credenciais; `Zeroizing<String>` no corpo de regras que alimenta a injeção; buffers de rebuild em escopo (streaming por arquivo); resto RAII padrão.
- **Cobertura: 95% com gate no CI** (`cargo llvm-cov --fail-under-lines 95`), sem exclusões de arquivo. Testes: unitários no módulo, integração via API da lib, e2e com `assert_cmd` (inclui exit codes 2/3).

Detalhes completos: `docs/design.md` seção 17.

## Pipeline de verificação (após haver código)

```bash
cargo fmt --check && cargo clippy -- -D warnings && cargo test && cargo llvm-cov --fail-under-lines 95
```

CI inclui também `cargo-audit`/`cargo-deny` (cadeia de dependências).
CI planejado do consumidor: `cordel lint --config --strict` → `cordel rebuild` → `cordel stale --check`.
