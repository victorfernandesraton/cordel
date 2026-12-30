---
id: cordel-design-reference
scope:
  - docs/**
tags: [design, reference]
priority: soft
status: active
kind: reference
rationale: the canonical design doc is searchable material, never injected whole
---

# cordel — Documento de Design

> CLI em Rust que permite a agentes de IA ler e gerenciar o acervo normativo de um projeto (regras, convenções, tabelas de decisão em `.md`) via índice embutido com injeção seletiva por escopo.
>
> Este documento consolida as decisões de design. É a fonte canônica: alterações de design entram aqui primeiro.

---

## 1. Problema

LLMs hoje geram e consomem regras/contexto em arquivos `.md` dispersos (`AGENTS.md`, `CLAUDE.md`, `.cursorrules`, `docs/rules/*.md`). Esse modelo degrada em três frentes:

- **Tokens e contexto**: o `.md` é injetado inteiro; a maior parte do conteúdo é irrelevante para a tarefa corrente. Medidas de ferramentas equivalentes indicam que 90%+ dos tokens injetados são desperdício estrutural.
- **Escopo plano**: um `.md` não carrega metadados — não dá para filtrar por módulo, tipo de tarefa ou prioridade. As opções ruins são "injetar tudo" ou "injetar nada".
- **Versionamento temporal**: saber "qual era o conjunto de regras em março" depende de `git log` em texto.

## 2. Solução

Um CLI (`cordel`) que os agentes invocam por tarefa. Os `.md` continuam sendo a fonte editável e versionada no Git; o cordel os indexa num banco embutido (DuckDB) e, a cada tarefa, injeta **só** as regras aplicáveis ao escopo — com medição de tokens para provar a economia.

```mermaid
flowchart LR
    A["docs/rules/*.md<br/>fonte (Git)"] -->|rebuild| B["DuckDB<br/>índice derivado (gitignored)"]
    T["tarefa + paths"] --> C
    B --> C["cordel context<br/>matching por escopo"]
    C -->|formato col=val| D["prompt do agente<br/>economia de 80-95%"]
    C -->|relatório stderr| M["--measure<br/>injetado vs baseline"]
```

Decisões de fundo que sustentam o design:

- **`.md` como interface humana, não mecanismo de consulta do modelo.** O banco é a fonte estruturada; `.md` gerado é espelho para leitura humana e versionamento.
- **Escopo como metadado estruturado** (globs, prioridade, tags, status) — o ganho não vem de "guardar em SQLite/DuckDB", vem da filtragem que a estrutura viabiliza.
- **DuckDB escolhido sobre SQLite** porque: extensão vetorial nativa (VSS/HNSW), leitura direta de JSON/Parquet do repositório sem import, consultas analíticas colunares rápidas, e a fonte normativa pode continuar em texto diffável no Git enquanto o índice binário é derivado. O padrão de carga ("um curador escreve, muitos leem") torna contenção de escrita irrelevante.
- **Tabelas Markdown são dados, não texto**: extração tabular preservando posição (`row_idx`, `col_idx`), com busca lexical sobre uma visão de texto derivada — nunca a tabela inteira no prompt.
- **Diagramas e mídia também são estrutura**: blocos ` ```mermaid ` (e afins) e referências de imagem são extraídos e buscáveis pelo mesmo mecanismo — busca primeiro, injeta só o diagrama/referência que casou.

## 3. Princípios inegociáveis

1. **`.md` é a fonte da verdade**, versionada no Git. O cordel nunca apaga nem substitui `.md` — interfacia a escrita e a gestão.
2. **Índice é derivado e descartável**: `.cordel/index.duckdb` é gitignored, reconstruído por `cordel rebuild`. Nunca commitar, nunca editar à mão.
3. **Fonte versionável em texto diffável** (`.md`); nunca binário (Parquet/`.db`) no Git.
4. **Injeção compacta**: formato `col=val` por linha (estilo TSV), nunca JSON cru (2–3× mais caro em tokens).
5. **Curadoria humana no centro**: regras ganham escopo/prioridade na escrita; ferramentas de extração automática sem revisão viram depósito de ruído.

## 4. Stack

| Componente | Escolha | Observação |
|---|---|---|
| Linguagem | Rust | crate `cordel-cli`, binário `cordel` |
| CLI | `clap` | |
| Matching de escopo | `globset` (do ripgrep) | compilado uma vez; matching O(1)–O(log n) |
| Respeitar `.gitignore` | `ignore` (do ripgrep) | opcional (`--respect-gitignore`, default on) |
| Índice | DuckDB (crate `duckdb`) | |
| Parse de Markdown | `pulldown-cmark` | extensão de tabelas (GFM) |
| Contagem de tokens | `tiktoken-rs` | heurística `~chars/4` (ASCII) / `~chars/3` (texto acentuado) como fallback |
| Distribuição | `cargo install cordel` | |

Env vars: `CORDEL_*` — `CORDEL_MODEL`, `CORDEL_WRITE`, `CORDEL_DB`, `CORDEL_EXTRA_RULES`.

## 5. Modelo de dados

### 5.1 Frontmatter das regras

Cada regra vive num `.md` com frontmatter:

```yaml
---
id: auth-export-permissions
scope:
  - src/api/reports/**
  - src/web/admin/reports/**
  - "!src/api/reports/legacy/**"
  - "!**/__fixtures__/**"
tags: [auth, export]
priority: hard        # hard | soft
status: active        # active | deprecated | proposal
rationale: "porquê da regra (o que hoje fica num parágrafo solto)"
---
```

Campos obrigatórios (configurável em `lint.require_fields`): `id`, `scope`, `tags`, `priority`, `status`, `rationale`.

- Sem `scope` → aplica sempre.
- `kind` define a classe: `rule` (injetável, default quando ausente) ou `reference` — **buscável, nunca injetado** (specs/runbooks ficam no índice para `search`/`list --only reference` sem poluir o contexto).
- `status: deprecated` → sai da injeção, fica no acervo para histórico.
- `priority` ordena apresentação e a truncagem por budget; `hard` nunca é truncado.

### 5.2 Tabelas Markdown → estrutura tabular

Tabelas do acervo são extraídas como estrutura, não texto:

```sql
-- metadados da tabela extraída
CREATE TABLE md_table (
  id INTEGER PRIMARY KEY,
  source_path TEXT,      -- ex: docs/rules/auth.md
  source_hash TEXT,      -- detecta staleness quando o .md muda
  name TEXT,             -- heading/caption da tabela
  n_cols INTEGER,
  n_rows INTEGER
);

CREATE TABLE md_column (
  table_id INTEGER, col_idx INTEGER, name TEXT,
  dtype TEXT,            -- declarado na curadoria; inferência automática não é confiável
  PRIMARY KEY (table_id, col_idx)
);

CREATE TABLE md_row (
  table_id INTEGER, row_idx INTEGER,
  row_json TEXT,         -- {"papel":"admin","recurso":"*","acao":"allow"}
  text_flat TEXT,        -- "admin * allow" — derivado, para busca lexical
  PRIMARY KEY (table_id, row_idx)
);
```

- A posição vive em `(row_idx, col_idx)`; o valor em `row_json`; a busca lexical em `text_flat` (FTS).
- Busca semântica opcional: embedding por **linha** (não por tabela — tabela inteira dilui o sinal), índice vetorial no DuckDB (VSS).
- Tabelas marcadas como `rule` entram na injeção seletiva; `reference` só sob consulta explícita.
- Edge cases de parse: células mescladas/multi-linha exigem regra explícita de extração (parsers achatarem); dtype com valores mistos exige declaração; `source_hash` para staleness — sem isso o índice vira mentira silenciosa.

### 5.3 Diagramas e mídia embutida

O mesmo princípio das tabelas se aplica aos blocos não-tabulares do `.md`: o que é estrutura não pode virar texto opaco no índice.

**Diagramas (` ```mermaid `, PlantUML, ASCII art)** — extraídos por bloco:

```sql
CREATE TABLE md_block (
  id INTEGER PRIMARY KEY,
  source_path TEXT,     -- arquivo .md de origem
  source_hash TEXT,     -- staleness, igual às tabelas
  kind TEXT,            -- mermaid | plantuml | ascii | code
  block_idx INTEGER,    -- posição do bloco no arquivo
  heading TEXT,         -- seção onde o bloco vive
  text_flat TEXT        -- derivado para busca lexical: nomes de nós, labels de arestas, palavras de relação
);
```

- **Busca primeiro, injeção seletiva depois**: a busca lexical (`text_flat`) localiza o diagrama relevante; o `context` injeta o **código-fonte do diagrama que casou** — agentes raciocinam sobre Mermaid como texto, mas o diagrama é caro em tokens, então só entra quando aplicável à tarefa.
- Pós-MVP: extração de nós/arestas para tabelas `md_block_node` / `md_block_edge`, viabilizando consultas tipo "quais diagramas citam o módulo X" e reconstrução/reuso do grafo.
- Tabelas de decisão e diagramas de arquitetura são os blocos de maior valor no acervo — a marcação `rule` vs `reference` (como nas tabelas) evita poluir o contexto com diagramas de referência que não afetam a decisão corrente.

**Imagens (`![alt](path)`)** — o índice guarda o *referencial*, não o binário:

- Armazena: path, alt text, caption, posição e `source_hash`.
- Buscável lexicalmente por alt/caption (e por referência textual no corpo).
- A injeção devolve o path — o agente/humano abre a imagem por conta própria. Sem OCR no MVP.
- OCR (texto dentro de capturas de tela/diagramas rasterizados) fica como pós-MVP explícito (seção 18).

- Mesma disciplina das tabelas: `source_hash` para staleness, `--kind diagram|table|image` no `list`, e busca lexical sobre visão derivada (`text_flat`) — nunca o bloco inteiro no índice de busca.

### 5.4 Tabelas do índice (DuckDB)

| Tabela | Papel |
|---|---|
| `rule` | regras do acervo: id, frontmatter, corpo, `token_count` pré-calculado |
| `rule_scope` | `(rule_id, pattern, is_negative, order_idx)` — globs normalizados; evita recompilar `GlobSet` a cada invocação |
| `source_file` | arquivos expandidos de `rules.dirs`, com mtime e hash |
| `md_table` / `md_column` / `md_row` | extração tabular (5.2) |
| `md_block` | extração de diagramas e referências de mídia (5.3) |
| `tokens.db` (SQLite separado, em cache) | cache `sha256(texto) → token_count` |

## 6. Semântica de escopo (gitignore-style)

**Modelo mental: `scope` é um `.gitignore` invertido.** Motor: `globset` + semântica gitignore.

### 6.1 Regras de matching

1. Padrão positivo casando → regra aplica.
2. Padrão negativo casando → regra não aplica, mesmo que positivo tenha casado.
3. **Último match vence** (ordem importa, como em `.gitignore`).
4. Sem `scope` → aplica sempre (`scope: ["**"]` é redundante).
5. Só negativos (`["!src/legacy/**"]`) → aplica a tudo exceto aquilo — forma limpa de "vale em todo lugar menos em legacy".

### 6.2 Sintaxe suportada

| Padrão | Casa com |
|---|---|
| `src/api/**` | tudo abaixo de `src/api/` |
| `src/**/*.py` | qualquer `.py` recursivo |
| `*.md` | `.md` na raiz do repo apenas |
| `src/api/*` | arquivos diretos de `src/api/` (não recursivo) |
| `src/{api,web}/**` | brace expansion |
| `!src/api/legacy/**` | negação — exclui mesmo após match positivo |

### 6.3 Resolução no `context`

```text
para cada regra com scope:
  if algum padrão positivo casa com algum --path
     E nenhum padrão negativo casa com algum --path:
       regra é aplicável
```

- `cordel context "<task>" --path X --path Y` (forma manual, mais confiável) — ou extração automática de paths do texto da tarefa (tokens com `/`, extensão conhecida, estrutura do repo), validada contra `context.infer_roots`.
- Sem path inferido → modo degradado: seleção por afinidade textual/tags (busca lexical + vetorial), marcado com `# heuristic (no path inferred)`. O escopo continua usado por `list --scope` e `lint`, só não filtra injeção.
- Escopos sobrepostos (ex.: `src/api/reports/**` e `**`): **ambas** as regras entram; `priority` ordena apresentação, não substitui. Conflito semântico real (allow vs deny) é responsabilidade do `cordel dupes` (pós-MVP).
- `--explain` mostra por que cada regra entrou (qual padrão casou/negou); sem `--explain`, só a lista.

### 6.4 Edge cases fixados

| Caso | Tratamento |
|---|---|
| Path absoluto (`/tmp/**`) | rejeitado pelo lint — escopo é sempre relativo à raiz |
| `scope: []` (vazio) | rejeitado pelo lint — regra sem alvo é bug |
| Positivo+negativo que se anulam (`src/**` + `!src/**`) | lint avisa "escopo efetivamente vazio" |
| Arquivo renomeado (scope órfão) | lint avisa ("scope órfão — renomeou ou removeu?") |
| Symlinks | seguidos por default; `--no-follow-symlinks` disponível (o rebuild resolve antes de casar) |
| Case sensitivity | default sensível; flag `case_sensitive = "auto" \| true \| false` no config |
| Path não normalizado (`src/./api/../api/`) | normalizado antes de casar |
| Paths que o Git já ignora (`.env.local`, `__pycache__`) | `--respect-gitignore` (default on) |

## 7. config.toml

Arquivo em **dois locais válidos** (design v0.1.1): `cordel.toml` na raiz do repo (preferido — arquivo visível é escolha explícita) ou `.cordel/config.toml` (encapsulado). Precedência em duplicação: `cordel.toml` vence, e o `lint --config` **avisa** sobre a duplicação. O estado derivado (índice, cache, proposals, stats) vive sempre em `.cordel/`. Princípios: todo campo de path aceita string **ou** lista (single é açúcar para lista de um); globs em todos os campos de path, com a mesma sintaxe do frontmatter; paths relativos à raiz do repo.

**Filosofia frontmatter-first (v0.1.1)**: o default de `rules.dirs` é `["**/*.md"]` — **qualquer `.md` com frontmatter válido é uma regra, onde quer que viva**; arquivos sem frontmatter são skipados pelo rebuild. Não existe "pasta de rules" prescrita. As exclusões de vendoring vêm do **próprio `.gitignore` do projeto** (respeitado pelo motor via crate `ignore` do ripgrep: gitignore + hidden dirs), não de listas hardcoded; `rules.ignore` continua como filtro extra do usuário.

```toml
# .cordel/config.toml

[repo]
root = "."                       # default: pasta do config

[index]
path = ".cordel/index.duckdb"    # arquivo único — sem lista/glob
proposals = ".cordel/proposals.jsonl"
cache_dir = ".cordel/cache"

[rules]
# aceita string OU lista, aceita globs e negação
dirs = [
  "docs/rules/**/*.md",
  "services/*/RULES.md",
  "packages/*/docs/rules/**/*.md",
  "!**/node_modules/**",
  "!**/__fixtures__/**",
]
# o indexador nunca lê (herda .gitignore por default)
ignore = [".git/**", "**/*.min.md", "**/draft/**"]
case_sensitive = "auto"          # "auto" | true | false

[context]
default_budget = 2000
infer_roots = ["src/**", "docs/**", "tests/**"]  # paths inferíveis do texto da tarefa
fallback_scopes = []             # se não inferir path, aplica estes escopos como fallback

[lint]
require_fields = ["id", "scope", "tags", "priority", "status", "rationale"]
exclude = ["docs/rules/draft/**", "**/README.md"]
fail_on = "error"                # "warning" | "error"

[propose]
allow_targets = ["docs/rules/**"]  # restringe escopo de escrita do agente

[tokens]
default_model = "gpt-4o"         # usado quando --model/CORDEL_MODEL ausentes
```

Interpolação de variáveis: `${repo.root}`, `${workspace}`, `${env:VAR}` — resolvidas na ordem env → workspace → repo.root.

### 7.1 Suporte por campo

| Campo | Lista | Glob | Negação `!` |
|---|:---:|:---:|:---:|
| `rules.dirs` | ✅ | ✅ | ✅ |
| `rules.ignore` | ✅ | ✅ | ❌ (já é exclusão) |
| `context.infer_roots` | ✅ | ✅ | ✅ |
| `context.fallback_scopes` | ✅ | ✅ | ❌ |
| `lint.exclude` | ✅ | ✅ | ❌ |
| `propose.allow_targets` | ✅ | ✅ | ❌ |
| `index.path` | ❌ | ❌ | ❌ (arquivo único) |

Regra geral: campo que lista paths de **leitura** aceita glob + negação; campo de **escrita/regra** aceita glob (negação raramente faz sentido); **arquivo único** não aceita nem um nem outro.

### 7.2 Precedência

CLI > frontmatter > config. A config **não sobrescreve** frontmatter — ela define apenas: o que entra no índice (`rules.dirs`, `rules.ignore`), o que sai do lint (`lint.exclude`) e os fallbacks quando o `context` não infere path (`fallback_scopes`, `default_budget`).

### 7.3 Extends (opcional, monorepo)

```toml
# services/reports/.cordel.toml
extends = "../../.cordel/config.toml"

[rules]
dirs = ["rules/**/*.md"]   # substitui o herdado (não soma)
```

Resolve raiz primeiro, filho depois. `dirs += [...]` acrescenta. Para o MVP, sobrescrever é suficiente.

## 8. Comandos

### 8.1 MVP

| Comando | Contrato |
|---|---|
| `cordel rebuild [--list]` | expande `rules.dirs` (gitignore-respecting), parseia frontmatter e tabelas, indexa no DuckDB com hash/mtime por arquivo; pré-calcula `token_count` de cada regra; grava globs em `rule_scope`. **Também faz refresh de proposals** (candidates novos entram em `proposals.jsonl`, idempotente). `--list` mostra o que expandiu |
| `cordel context "<task>" [--path X]... [--budget N] [--measure] [--explain] [--format text\|md\|json]` | injeta só regras aplicáveis no stdout (formato `col=val`); relatórios no **stderr** |
| `cordel lint [--config] [--strict]` | valida config (padrões sem match, exclusões suspeitas, **config duplicada**), escopos vazios/órfãos/absolutos, campos obrigatórios |
| `cordel count <arquivo\|->` | conta tokens de um texto (stdin com `-`) |

### 8.2 Pós-MVP (implementado, salvo indicado)

| Comando | Papel | Status |
|---|---|---|
| `cordel init [--force] [--local]` | **setup repo-aware de primeira vez**: escaneia o layout de `.md` (sem prescrever pastas), escreve o config (`cordel.toml` na raiz, ou `.cordel/config.toml` com `--local`), mescla state em `.gitignore` (idempotente), **gera proposals** (pipeline de migração embutido) e imprime o report com hints de `kind` + template de frontmatter. **Cria zero diretórios**; recusa se já inicializado | ✅ v0.1.1 |
| `cordel mine [--format text\|json] [--depth N]` | inventário instantâneo de layout para agentes: clusters por path/subpath com contagens, adoção de frontmatter, `kind_hint`, amostras de headings e `moat_candidates`. O harness/LLM usa o JSON para decidir a organização por projeto | ✅ v0.1.1 |
| `import` | **REMOVIDO em v0.1.1** — a lógica virou pipeline compartilhado (`proposals::refresh`), executada por `init` (primeira vez) e `rebuild` (refresh contínuo). Breaking change em 0.x | ✅ consolidado |
| `propose` | proposta de regra nova em `.cordel/proposals.jsonl` (id kebab-case, `propose.allow_targets` restritivo, corpo por `--file` ou stdin); revisão humana obrigatória | ✅ |
| `list --scope <path\|glob> [--tag] [--kind rule\|table\|diagram\|image] [--only rule\|reference]` | regras e blocos que aplicam ao path (inverso do `context`, mesmo motor); `--kind` consulta artefatos no índice | ✅ |
| `search <query> [--semantic]` | busca lexical (regras + md_row + md_block) rankeada por hits; `--semantic` usa embeddings locais com cosseno em Rust | ✅ lexical; semântica com `hashing-256` |
| `stats` | histórico em `.cordel/stats.jsonl` — **gravado automaticamente por `context`** (append-only) | ✅ |
| `doctor [--tokens]` | agregação de `stats.jsonl`: invocações, economia %, regras mais injetadas | ✅ |
| `mirror [--force]` | gera `AGENTS.md` espelho com só as regras `always`; recusa sobrescrever arquivo humano sem `--force` | ✅ |
| `fmt [--check]` | normaliza **só o frontmatter** (ordem canônica de campos, corpo byte-a-byte). **Desvio deliberado de 6.3**: a ordem dos globs de scope é preservada — último-match-vence significa que reordenar é mudança semântica, não formatação | ✅ |
| `embed [--model]` | embeddings locais offline: backend default `hashing-256` (FNV-1a feature hashing, 256 dims, L2), vetores em `rule_embedding`; `search --semantic` faz cosseno em Rust. Modelo ONNX local (fastembed) é evolução futura — escolha do modelo em aberto | ✅ backend hashing |
| `dupes [--min-words]` | conflito potencial entre regras ativas: sobreposição de escopos (sonda bidirecional de padrões positivos como paths no motor do par) + tags/palavras de corpo compartilhadas; **heurístico, sem LLM** (princípio zero API) | ✅ v1 |
| `stale --check` | `cordel stale`: falha (exit 1) se hash de origem divergiu do índice | ✅ |

### 8.3 Contratos de comportamento do `context`

- **`--budget` é contrato, não sugestão**: regras `hard` entram sempre — se `hard` sozinho estourar, inclui tudo e avisa (`⚠ budget excedido: 450t em regras hard > 500t`). **Nunca truncar regra hard.** `soft` entra se sobrar espaço (ordem: maior → menor prioridade, empate por mais recente).
- `--budget=0` = ilimitado. `--on-exceed=fail` → exit code 3 (útil em CI e para o agente quebrar a tarefa).
- `--measure` escreve no **stderr**; stdout permanece puro com a injeção (piping seguro).
- Budget é verificado contra valores pré-calculados no índice (contagem do rebuild), não contra tokenização em tempo real — `--budget` sem latência.

## 9. Medição de tokens

O medidor não é feature acessória — é o mecanismo que **prova** que o cordel funciona. `--measure` reporta:

```text
[injeção]
regras aplicáveis: 3 (de 47)
tokens injetados: 184
budget: 2000 (9% usado)

[baseline — sem filtragem]
.md que seriam lidos por inteiro: docs/rules/auth.md (412t), api.md (287t), errors.md (631t)
tokens baseline: 1.330

[economia]
delta: -1.146 tokens (-86%)
```

- **Baseline realista** (default): `.md` completos das regras que casaram com o escopo + `.md` de todas as regras `hard`. `--baseline=full` (todo o acervo) disponível para relatórios — pessimista, serve a marketing, não a medição diária.
- Tokenizer por modelo: OpenAI via `tiktoken-rs` (encoding correto por modelo); Claude via aproximação empírica (~1.1×, marcada com `~` na saída); desconhecido/offline via heurística `chars/4` ASCII, `chars/3` acentuado — sempre avisando (`⚠ using heuristic (no model configured)`).
- Resolução do modelo: `--model` > env `CORDEL_MODEL` > `tokens.default_model` no config.
- Cache por hash (`sha256(texto) → count`) em `.cordel/cache/tokens.db`; contagem pré-calculada no rebuild gravada em `rule.token_count`.
- **Contar a string final do stdout** é o único número honesto para o budget. Token ≠ char: nunca usar contagem de caracteres como proxy; heurística sempre marcada com `~`.
- Cada invocação loga uma linha em `.cordel/stats.jsonl` (append-only, gitignored):
  `{"ts":"…","cmd":"context","rules":[…],"injected":184,"baseline":1330,"model":"gpt-4o","budget":2000}`

## 10. Injeção compacta (formato)

A formatação da saída importa tanto quanto o armazenamento. Exemplo real:

```text
[regra: auth.md#permissoes | linhas 2-4 de 12]
papel=analyst  recurso=export  acao=allow
papel=viewer   recurso=export  acao=deny
papel=admin    recurso=*       acao=allow
```

- Três linhas em vez de 12; sem cabeçalho repetido; sem JSON com chaves entre aspas.
- O filtro por coluna (`WHERE recurso IN (tarefa.recursos) OR acao='deny'`) + formatação compacta é o que produz a economia de 80–95% — não o banco em si.
- Mudar o `--format` muda o custo: `text` vs `json` pode dobrar os tokens; `--measure` mostra o custo por formato para o agente decidir informado.

## 11. Layout do repositório (consumidor do cordel)

```text
repo/                         # layout EXEMPLO — não prescrito (v0.1.1):
├── cordel.toml               # config na raiz (ou .cordel/config.toml)
├── AGENTS.md                 # espelho always-on (gerado por cordel mirror)
├── docs/
│   ├── adr/                  # ADRs: 1 arquivo = 1 decisão (kind: rule)
│   ├── specs/                # specs: kind: reference (buscável)
│   └── rules/                # convenção opcional — regras podem viver em
│   └── ...                   # QUALQUER pasta (frontmatter é o marcador)
├── src/auth/RULES.md         # regra ao lado do código que governa
└── .cordel/
    ├── index.duckdb          # derivado, gitignored
    ├── proposals.jsonl       # append-only, gitignored
    ├── stats.jsonl           # append-only, gitignored
    └── cache/
```

Instrução de convenção no AGENTS.md do consumidor (fallback — via primária é hook, seção 12):

```markdown
Antes de qualquer tarefa: `cordel context "<descrição>"`
```

CI do consumidor:

```yaml
- run: cordel lint --config --strict   # falha se config inválida
- run: cordel rebuild                  # expande rules.dirs, indexa
- run: cordel stale --check            # falha se índice desatualizado
```

O pior modo de falha é o silencioso: diretório movido, `rules.dirs` esquecido, e o índice para de ver regras sem ninguém notar. O `lint --config` transforma isso em warning visível; o `stale --check` bloqueia o CI.

## 12. Integração com harnesses

O cordel não substitui o harness (OpenCode, Claude Code, Cursor, Copilot) — ocupa a camada normativa que os harnesses resolvem mal. A decisão mais importante desta seção: **o valor só se materializa se a injeção não depender de o agente lembrar de chamar o CLI**.

### 12.1 Vias de injeção, em ordem de robustez

1. **Hook do harness (via primária)**: um hook `session-start` / `user-prompt-submit` roda `cordel context "<tarefa>"` e injeta a saída direto no contexto — o agente não precisa lembrar de nada. É o padrão Aelfrice: regras injetadas por mecanismo, não por disciplina.
   - OpenCode: plugin/hook de sessão.
   - Claude Code: hooks nativos (`SessionStart`, `UserPromptSubmit`).
   - Cursor/Copilot: via `.cursor/rules` apontando para o acervo ou script equivalente.
2. **Convenção no AGENTS.md (fallback)**: `Antes de qualquer tarefa: cordel context "<descrição>"`. Frágil — depende de o agente obedecer, que é exatamente o modo de falha que o design critica. Só para harnesses sem hook.
3. **CI (garantia indireta)**: `stale --check` e `lint --strict` mantêm o índice íntegro, mas não garantem injeção.

```mermaid
flowchart TD
    P["tarefa do usuário"] --> H{"hook do harness"}
    H -->|"session-start /<br/>prompt-submit"| C["cordel context<br/>+ saída injetada"]
    H -->|"harness sem hook"| A["AGENTS.md:<br/>convenção (fallback)"]
    A --> C2["agente roda cordel<br/>por disciplina — frágil"]
    C --> D["prompt com só regras<br/>aplicáveis"]
```

### 12.2 Fronteira com o AGENTS.md do harness

O harness injeta `AGENTS.md` inteiro **além** do que o cordel injeta. Sem limite claro, o imposto de contexto é pago duas vezes. Regra de fronteira:

- **`AGENTS.md` = espelho de regras `always`** — poucas, pequenas, geradas pelo cordel (`cordel mirror`, pós-MVP: `SELECT` das regras sem `scope` renderizadas em `.md`).
- **Acervo cordel = regras com `scope`** — tudo que só vale para certos paths/tarefas.
- Regra prática: *se tem `scope`, vai no acervo; se é always-on, pode ir no espelho.* Nunca duplicar conteúdo nos dois.

Isso mantém a fonte única no acervo (princípio 1) e o `.md` como view para humanos e para o harness (princípio "`.md` como interface humana").

### 12.3 Fronteira de cobertura (o que o cordel NÃO resolve)

| Camada do projeto agênico | Mecanismo | Cordel? |
|---|---|:---:|
| **Normativa** — regras, convenções, decisões estruturadas, tabelas/diagramas do acervo | cordel (`context`, `search`, `list`) | ✅ único dono |
| Always-on mínimo (o que todo agente precisa saber sempre) | espelho `AGENTS.md` gerado pelo cordel | ✅ via espelho |
| **Memória episódica** — "o que foi feito ontem", fatos aprendidos por sessão | MCP memory / fora do escopo | ❌ |
| **Coordenação multi-agente** — estado de tarefas, concorrência de escrita | harness (worktrees, subagentes, filas) | ❌ |
| **Conhecimento do código em si** | grep/indexador do harness | ❌ |

Escopo deliberado: o cordel é a camada normativa curada. Não é memória, não é orquestração, não é busca de código — e não deve tentar ser (extração automática de "fatos" sem revisão vira depósito de ruído, princípio 5).

## 13. Escopo do MVP

> **Status (2026-12-30, v0.1.1): MVP e pós-MVP implementados e validados, com a consolidação frontmatter-first.** Novidades da 0.1.1: **`cordel init`** repo-aware (config na raiz `cordel.toml` ou `--local`, zero diretórios prescritos, proposals geradas), **`cordel mine`** (inventário de layout em JSON/texto para o agente decidir a organização), **`import` consolidado** em pipeline compartilhado (`proposals::refresh` executado por init e rebuild — refresh contínuo e idempotente), default `rules.dirs = ["**/*.md"]` (frontmatter é o marcador, não a pasta), exclusões de vendoring via **`.gitignore` do projeto** (crate `ignore` do ripgrep), config em dois locais com precedência e warning de duplicação. Todos os comandos das seções 8.1/8.2 funcionais, 200+ testes, gate de cobertura 95%, clippy limpo, CI/workflows paralelos com cache. Índice DuckDB com self-heal de schema. Restam na seção 18: modelo ONNX de embeddings e extensões de v2.

## Princípio transversal do pós-MVP: zero API externa

Todas as funcionalidades de "inteligência" rodam 100% offline: `import` é heurístico, `search --semantic` usa embeddings locais, `dupes` será heurístico. Nenhuma chave de API, nenhuma chamada de rede em runtime — isso é o que distingue o cordel das alternativas SaaS/proprietárias e mantém o `rebuild` instantâneo.

```mermaid
flowchart TD
    subgraph MVP["MVP (implementado)"]
        R[rebuild] --> X[context --budget --measure]
        L[lint --config] -.-> CI[CI: lint --strict, stale --check]
        CNT[count]
    end
    subgraph Pós-MVP
        IMP[import] ~~~ FMT[fmt] ~~~ P[propose] ~~~ LS[list/search] ~~~ ST[stats/doctor] ~~~ D[dupes]
    end
```

| Feature | MVP | Pós-MVP |
|---|:---:|:---:|
| `cordel count` | ✅ | |
| `--measure` com baseline realista | ✅ | |
| Cache de tokens por hash | ✅ | |
| `--budget` com truncagem por prioridade | ✅ | |
| `--model` + `default_model` no config | ✅ | |
| Extração de tabelas (`md_table`/`md_row`) | ✅ | |
| Extração de diagramas e mídia por bloco (`md_block`) | ✅ | |
| `cordel stats` (agregação) | ✅ | |
| `cordel doctor --tokens` | ✅ | |
| `--on-exceed=fail` | ✅ | |
| Nós/arestas de diagramas (`md_block_node`/`edge`) | | ✅ |
| OCR de imagens | | ✅ |
| `cordel import` (moat legado → acervo, alta prioridade) | | ✅ |
| Tokenizer Claude | heurística | ajuste empírico |
| `fmt`, `propose`, `list`, `search`, `stale`, `mirror`, `embed`, `dupes` | | ✅ |

O MVP fecha o argumento: "aqui está a injeção, aqui está o baseline, aqui está a economia". Estimativa de esforço: rebuild + context + lint em ~300–400 linhas de Rust.

## 14. Valor para humanos

O cordel não é só infraestrutura de agente — o mesmo índice que economiza tokens do modelo é o que torna o acervo navegável para o time humano:

- **`search` substitui o "onde estava aquela regra?"** — busca indexada no acervo inteiro (regras, tabelas, diagramas, imagens) em vez de `grep` entre arquivos `.md` dispersos.
- **`list --scope <arquivo>`** responde na hora "quais regras valem para este arquivo?" — o humano usa o mesmo motor de escopo que o agente, com o mesmo resultado.
- **`doctor --tokens`** aponta as regras infladas por custo de injeção — guia o curador humano a reescrever (ou tabularizar) o que pesa.
- **`stats`** mostra o que realmente é consultado — evidência objetiva para aposentar regras mortas em vez de carregá-las para sempre.
- **`propose`** centraliza propostas de edição do agente num único lugar (`.cordel/proposals.jsonl`) para revisão humana — em vez de o agente editar `.md` às cegas por aí.
- **`fmt`** normaliza o corpus (ordem de negativos, campos), mantendo o acervo consistente para leitura humana.

E o ganho de contexto do agente também é ganho humano direto: menos contexto desperdiçado por sessão significa mais trabalho útil concluído por execução, menos alucinação de regra inexistente e respostas consistentes com o que o time decidiu — sem depender de o agente "lembrar" de ler o `.md` certo.

## 15. Licença e estratégia de distribuição

- **Licença: `GPL-3.0-or-later`** (SPDX válido no crates.io; "or later" permite adotar uma GPL futura sem reescrever headers).
  - Racional: CLI local distribuído como binário — a GPL protege o binário distribuído; agentes chamando via `exec` não criam obra derivada. AGPL é irrelevante aqui (não há serviço de rede).
  - Tradeoff consciente: empresas com policy anti-GPL no toolchain podem resistir — aceito, pois a proteção contra fork proprietário pesa mais.
- **100% free, para sempre**: sem tier pago, sem quota, sem feature premium. O que se ganha é reputação e adoção — o corpus cross-harness, a economia mensurável e a governança entregues como bem comum ficam *mais fortes* como posicionamento contra as alternativas SaaS/proprietárias (Mem0, Cursor).
- **Sustentabilidade**: GitHub Sponsors/doações; crescimento por reputação (a identidade brasileira ajuda no nicho).
- **Onboarding é o funil**: sem tier pago, a porta de entrada do produto é o `cordel import` — fatia moats legados (`CLAUDE.md`, `AGENTS.md`, `.cursorrules`) em regras com escopo sugerido por LLM + revisão humana. Prioridade alta do pós-MVP, antes de `fmt`/`propose` na ordem de implementação.

## 16. Identidade

- **Nome**: `cordel` — literatura popular brasileira em versos estruturados; metáfora de regras organizadas em estrutura (frontmatter + tabelas + escopo), mantidas por gente comum. Seis letras, sem alias (`cor`, `cdl`, `crd` criam ambiguidade sem ganho real).
- **Frase do README**: *"Cordel — a literatura técnica do seu projeto: regras, convenções e diagramas em versos estruturados que agentes leem sem desperdiçar contexto."*
- **Mascote/identidade**: xilogravura (capa de cordel, P&B, tipografia nordestina).
- **Licença**: `GPL-3.0-or-later` — 100% free, sem tier pago (seção 15). Antes de publicar: verificar colisão em crates.io/cordel, cordel.dev, cordel.rs. Sufixos (`cordel-cli`, `cordel-rs`) resolvem sem mudar o nome.

## 17. Diretrizes de implementação (Rust)

Fecha a estrutura do crate (item aberto anterior). Decisões fixas para qualquer sessão de código.

### 17.1 Layout e estilo

- **Crate único `cordel-cli`, módulos planos**: `src/main.rs` fino + `lib.rs` com `cli`, `config`, `frontmatter`, `md` (tabelas/blocos), `scope` (globset), `index` (DuckDB), `inject`, `err`. Sem workspace multi-crate, sem camadas de trait antecipadas. Módulo só nasce quando o arquivo passa de ~400 linhas — **simples sobre esparçado**.
- **Never nested**: guard clauses + early return; **máximo 2 níveis de indentação por função** — nesting maior vira extração de helper. `match` com braços que retornam cedo em vez de `if/else` em cascata. Structs flat, sem aninhamento profundo de tipos; nomes diretos, sem wrappers "Manager/Service".
- **Sem async**: CLI sequencial — nada de tokio.
- **CLI**: `clap` derive, subcommands como enum.

### 17.2 Política de idioma

- **Código e CLI 100% em inglês, sempre**: help, mensagens de erro, labels de saída (`col=val`), nomes e doc-comments — sem exceção e sem mistura.
- **Documentação do repositório em PT-BR** (README, `docs/`, AGENTS.md) — a identidade brasileira vive nos docs, não no binário.

### 17.3 Erros e exit codes

- `thiserror` para o enum do domínio; `main` mapeia para exit codes fixos. Sem `panic` em path de usuário.

| Exit | Significado |
|---|---|
| `0` | ok |
| `1` | erro geral |
| `2` | lint com falhas |
| `3` | budget excedido (`--on-exceed=fail`) |

### 17.4 Política de memória (zeroize por critério, não por higiene teatral)

Zeroize não libera memória mais cedo — zera o conteúdo no drop. O "quando liberar" é controlado por escopo/RAII; zeroize garante que conteúdo sensível não fique no heap depois do free.

| Conteúdo | Tratamento |
|---|---|
| Credenciais (pós-MVP: chaves de embedding em config/env) | `secrecy::SecretString` (Zeroizing por baixo) desde o primeiro campo |
| Corpo de regras/blocos (podem conter política de segurança interna) | `Zeroizing<String>` nos buffers que alimentam a injeção — heap limpo depois do print |
| Buffers grandes do rebuild | alocados em escopo de função (RAII), streaming arquivo por arquivo — nunca o corpus inteiro em RAM |
| Resto | RAII padrão; **proibido** zeroize espalhado sem motivo real |

### 17.5 Testes e cobertura

- **Meta: 95% de cobertura, com gate no CI** — `cargo llvm-cov --fail-under-lines 95` junto de fmt/clippy/test. CI falha abaixo de 95%; **sem exclusões de arquivo** (módulo que não atinge ou ganha teste ou se simplifica).
- Estratégia: unitários colocados no módulo (`scope`, `frontmatter`, `md`, `inject` — lógica pura sem IO); integração via API da lib (não só via binário); e2e com `assert_cmd` + `predicates` rodando o binário real, incluindo caminhos de exit code (2 = lint, 3 = budget).
- Cadeia de dependências: `cargo-audit` / `cargo-deny` no CI.

## 18. Itens abertos

- **Modelo ONNX de embeddings** — substituir o backend `hashing-256` por modelo local (fastembed-rs, ex. MiniLM); escolha do modelo (qualidade vs tamanho do pacote) em aberto. O download único via HuggingFace é rede no primeiro uso, não API em runtime; alternativa zero-rede é shippar o modelo no crate (~90 MB).
- **`dupes` v2 (semântico)** — além da heurística v1, análise de conflito semântico real (allow vs deny na mesma célula de decisão) continua sem LLM, por tabela: comparar `md_row` de regras com escopos sobrepostos.
- **Índice vetorial HNSW** — migrar o cosseno em Rust para VSS/HNSW do DuckDB quando o corpus crescer (hoje é consulta linear, suficiente para ~milhares de regras).
- **`apply` de proposals** — bloqueado deliberadamente (decisão 4): o cordel nunca edita `.md` de regra; só se abrir a fronteira.
- Comportamento de `extends` em cadeia (raiz + múltiplos filhos) — design mínimo decidido, detalhes adiados.
- Cobertura de ramos de erro do índice (`index.rs`): erros de DB em runtime exigem falha simulada; gate global de 95% segue passando.
- OCR de imagens (texto dentro de capturas/diagramas rasterizados) — sem ele, imagens são buscáveis só por alt/caption.
- Nós/arestas de mermaid v2 — além de `flowchart/graph` (subgraph, estilos, clusters).
- **Heurísticas de import v2.1** — deteção de idioma dos stopwords (hoje lista fixa EN+PT), slicing por heading de nível 3 (`###`), ranking de proposals por afinidade com o repo.
