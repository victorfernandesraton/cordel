//! Markdown structure extraction: tables, fenced blocks and image refs.
//!
//! Tables, diagrams and media are data, not text (design sections 5.2/5.3):
//! position is preserved and a flattened text view is derived for search.

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

/// A markdown table extracted with row positions preserved.
#[derive(Debug, Clone, PartialEq)]
pub struct TableData {
    pub name: String,
    pub cols: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// A fenced code block (diagram candidates and code).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BlockData {
    pub kind: String,
    pub heading: String,
    pub text: String,
    /// Mermaid graph nodes (id, label) — only parsed for mermaid blocks.
    pub nodes: Vec<NodeDef>,
    /// Mermaid graph edges (src, dst, label).
    pub edges: Vec<EdgeDef>,
}

/// A node declared or referenced in a mermaid diagram.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeDef {
    pub id: String,
    pub label: String,
}

/// An edge between two nodes with its optional label.
#[derive(Debug, Clone, PartialEq)]
pub struct EdgeDef {
    pub src: String,
    pub dst: String,
    pub label: String,
}

/// An image reference; the binary is never stored, only the pointer.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageData {
    pub url: String,
    pub alt: String,
    pub title: String,
    pub heading: String,
}

/// Everything structural found in one markdown file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Extracted {
    pub tables: Vec<TableData>,
    pub blocks: Vec<BlockData>,
    pub images: Vec<ImageData>,
}

/// Extract structure from markdown content.
pub fn extract(content: &str) -> Extracted {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    let parser = Parser::new_ext(content, options);

    let mut extracted = Extracted::default();
    let mut heading = String::new();
    let mut in_heading = false;

    let mut table: Option<TableData> = None;
    let mut row: Option<Vec<String>> = None;
    let mut cell: Option<String> = None;
    let mut in_table_header = false;

    let mut block: Option<BlockData> = None;
    let mut current_image: Option<usize> = None;

    for event in parser {
        match event {
            Event::Start(Tag::Heading { .. }) => {
                heading.clear();
                in_heading = true;
            }
            Event::End(TagEnd::Heading(_)) => in_heading = false,
            Event::Start(Tag::Table(alignments)) => {
                let _ = alignments;
                table = Some(TableData {
                    name: heading.clone(),
                    cols: Vec::new(),
                    rows: Vec::new(),
                });
                in_table_header = true;
            }
            Event::End(TagEnd::Table) => {
                if let Some(data) = table.take() {
                    extracted.tables.push(data);
                }
            }
            Event::Start(Tag::TableHead) => {}
            Event::End(TagEnd::TableHead) => in_table_header = false,
            Event::Start(Tag::TableRow) => row = Some(Vec::new()),
            Event::End(TagEnd::TableRow) => {
                if let (Some(table_data), Some(cells)) = (table.as_mut(), row.take()) {
                    table_data.rows.push(cells);
                }
            }
            Event::Start(Tag::TableCell) => cell = Some(String::new()),
            Event::End(TagEnd::TableCell) => {
                if let (Some(table_data), Some(text)) = (table.as_mut(), cell.take()) {
                    if in_table_header {
                        table_data.cols.push(text);
                    } else if let Some(cells) = row.as_mut() {
                        cells.push(text);
                    }
                }
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(lang) => lang.to_string(),
                    CodeBlockKind::Indented => "indented".to_string(),
                };
                let block_kind = classify_block(&lang);
                block = Some(BlockData {
                    kind: block_kind.clone(),
                    heading: heading.clone(),
                    text: String::new(),
                    nodes: Vec::new(),
                    edges: Vec::new(),
                });
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some(mut data) = block.take() {
                    if data.kind == "mermaid" {
                        let (nodes, edges) = parse_graph(&data.text);
                        data.nodes = nodes;
                        data.edges = edges;
                    }
                    extracted.blocks.push(data);
                }
            }
            Event::Text(text) => {
                if in_heading {
                    heading.push_str(&text);
                    continue;
                }
                if let Some(index) = current_image {
                    if let Some(image) = extracted.images.get_mut(index) {
                        image.alt.push_str(&text);
                    }
                    continue;
                }
                if let Some(text_buffer) = cell.as_mut() {
                    text_buffer.push_str(&text);
                    continue;
                }
                if let Some(block_data) = block.as_mut() {
                    block_data.text.push_str(&text);
                }
            }
            Event::Start(Tag::Image {
                dest_url, title, ..
            }) => {
                extracted.images.push(ImageData {
                    url: dest_url.to_string(),
                    alt: String::new(),
                    title: title.to_string(),
                    heading: heading.clone(),
                });
                current_image = Some(extracted.images.len() - 1);
            }
            Event::End(TagEnd::Image) => current_image = None,
            Event::SoftBreak | Event::HardBreak => {
                if let Some(block_data) = block.as_mut() {
                    block_data.text.push('\n');
                }
            }
            _ => {}
        }
    }
    extracted
}

/// Map fenced language to block kind (mermaid/plantuml are diagram data).
fn classify_block(lang: &str) -> String {
    match lang.to_ascii_lowercase().as_str() {
        "mermaid" => "mermaid".to_string(),
        "plantuml" => "plantuml".to_string(),
        "" | "indented" => "code".to_string(),
        other => format!("code:{other}"),
    }
}

/// Flattened text of a table: one line per row, values space-joined.
pub fn table_text_flat(table: &TableData) -> String {
    let header = table.cols.join(" ");
    let mut lines = vec![header];
    for row in &table.rows {
        lines.push(row.join(" "));
    }
    lines.join("\n")
}

/// Row as a `col=val` map string, the compact injection format.
pub fn row_json(table: &TableData, row: &[String]) -> String {
    let mut pairs: Vec<String> = Vec::new();
    for (index, value) in row.iter().enumerate() {
        let column = table.cols.get(index).cloned().unwrap_or_default();
        pairs.push(format!("{column}={value}"));
    }
    pairs.join(" ")
}

/// Flattened text of a block: node names and edge labels for search.
pub fn block_text_flat(block: &BlockData) -> String {
    block
        .text
        .lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Parse a mermaid flowchart into nodes and edges (best effort, no regex).
///
/// Supported line shapes:
/// - `A[label]` — node declaration
/// - `A --> B`, `A -->|text| B`, `A -- text --> B` — edges
pub fn parse_graph(text: &str) -> (Vec<NodeDef>, Vec<EdgeDef>) {
    let mut nodes: Vec<NodeDef> = Vec::new();
    let mut edges: Vec<EdgeDef> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty()
            || line.starts_with("%%")
            || line.starts_with("flowchart")
            || line.starts_with("graph")
            || line.starts_with("@startuml")
        {
            continue;
        }
        match split_edge(line) {
            Some((src, label, dst)) => {
                push_node(&mut nodes, &src);
                push_node(&mut nodes, &dst);
                collect_inline_nodes(line, &mut nodes);
                edges.push(EdgeDef { src, dst, label });
            }
            None => {
                if let Some(node) = parse_node(line) {
                    push_node(&mut nodes, &node.id);
                    if !node.label.is_empty() {
                        if let Some(existing) = nodes.iter_mut().find(|n| n.id == node.id) {
                            existing.label = node.label;
                        }
                    }
                }
            }
        }
    }
    (nodes, edges)
}

/// First word of a segment (alphanumeric identifier).
fn first_word(segment: &str) -> String {
    segment
        .trim()
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .find(|word| !word.is_empty())
        .unwrap_or_default()
        .to_string()
}

/// Split `A --> B` variants; returns (src, label, dst) or None.
///
/// Labels come from `A -- label --> B`, `A -->|label| B` or the right-side
/// pipe form; the source side may carry `-- label --` before the arrow.
fn split_edge(line: &str) -> Option<(String, String, String)> {
    let arrow = line.find("-->")?;
    let (mut left, right) = (line[..arrow].trim(), line[arrow + 3..].trim());
    let mut label = String::new();
    if let Some(dash) = left.find("--") {
        label = left[dash + 2..].trim().trim_matches('-').trim().to_string();
        left = left[..dash].trim();
    }
    let src = first_word(left);
    if src.is_empty() {
        return None;
    }
    let (right_label, dst_part) = extract_label(right);
    if label.is_empty() {
        label = right_label;
    }
    let dst = first_word(dst_part);
    if dst.is_empty() {
        return None;
    }
    Some((src, label, dst))
}

/// Handle `|text| rest` and `-- text --> B` label positions.
fn extract_label(right: &str) -> (String, &str) {
    if let Some(rest) = right.strip_prefix('|') {
        if let Some(end) = rest.find('|') {
            return (rest[..end].trim().to_string(), &rest[end + 1..]);
        }
    }
    if right.starts_with("--") {
        if let Some(end) = right.find("-->") {
            let label = right[2..end].trim().trim_matches('-').trim();
            return (label.to_string(), &right[end + 3..]);
        }
    }
    (String::new(), right)
}

/// Parse `A[label]`, `A(label)`, `A{label}` node declarations.
fn parse_node(line: &str) -> Option<NodeDef> {
    let id = first_word(line);
    if id.is_empty() {
        return None;
    }
    let rest = line[id.len()..].trim();
    if !(rest.starts_with('[') || rest.starts_with('(') || rest.starts_with('{')) {
        return None;
    }
    let label = rest
        .trim_start_matches(['[', '(', '{'])
        .trim_end_matches([']', ')', '}'])
        .trim()
        .to_string();
    Some(NodeDef { id, label })
}

/// Insert node if not present (inline `A[label]` labels picked from edge lines).
fn push_node(nodes: &mut Vec<NodeDef>, id: &str) {
    if id.is_empty() || nodes.iter().any(|node| node.id == id) {
        return;
    }
    nodes.push(NodeDef {
        id: id.to_string(),
        label: String::new(),
    });
}

/// Pick `id[label]` / `id(label)` / `id{label}` inline declarations from an
/// edge line and attach the labels to the collected nodes.
fn collect_inline_nodes(line: &str, nodes: &mut Vec<NodeDef>) {
    let openers = ['[', '(', '{'];
    let closers = [']', ')', '}'];
    for (open_index, open) in line.char_indices() {
        if !openers.contains(&open) {
            continue;
        }
        let id_start = line[..open_index]
            .rfind(|c: char| !(c.is_alphanumeric() || c == '_'))
            .map(|pos| pos + 1)
            .unwrap_or(0);
        let id = line[id_start..open_index].to_string();
        if id.is_empty() {
            continue;
        }
        let Some(close_rel) = line[open_index..].find(|c| closers.contains(&c)) else {
            continue;
        };
        let close_index = open_index + close_rel;
        let label = line[open_index + 1..close_index].trim().to_string();
        if label.is_empty() {
            continue;
        }
        match nodes.iter_mut().find(|node| node.id == id) {
            Some(node) => node.label = label,
            None => nodes.push(NodeDef { id, label }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_table_with_positions() {
        let content = "# Permissoes\n\n| papel | recurso | acao |\n|---|---|---|\n| admin | * | allow |\n| viewer | export | deny |\n";
        let extracted = extract(content);
        assert_eq!(extracted.tables.len(), 1);
        let table = &extracted.tables[0];
        assert_eq!(table.name, "Permissoes");
        assert_eq!(table.cols, vec!["papel", "recurso", "acao"]);
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.rows[0], vec!["admin", "*", "allow"]);
        assert_eq!(table.rows[1], vec!["viewer", "export", "deny"]);
    }

    #[test]
    fn extracts_mermaid_block_as_diagram() {
        let content = "```mermaid\nflowchart LR\n  A[auth] --> B[db]\n```\n";
        let extracted = extract(content);
        assert_eq!(extracted.blocks.len(), 1);
        let block = &extracted.blocks[0];
        assert_eq!(block.kind, "mermaid");
        assert!(block.text.contains("flowchart"));
    }

    #[test]
    fn extracts_code_block_as_code() {
        let content = "```rust\nfn main() {}\n```\n";
        let extracted = extract(content);
        assert_eq!(extracted.blocks[0].kind, "code:rust");
    }

    #[test]
    fn extracts_image_reference() {
        let content = "![architecture diagram](img/arch.png \"Architecture\")\n";
        let extracted = extract(content);
        assert_eq!(extracted.images.len(), 1);
        let image = &extracted.images[0];
        assert_eq!(image.url, "img/arch.png");
        assert_eq!(image.title, "Architecture");
        assert_eq!(image.alt, "architecture diagram");
    }

    #[test]
    fn indented_code_block_classifies_as_code() {
        let content = "    fn indented() {}\n";
        let extracted = extract(content);
        assert_eq!(extracted.blocks[0].kind, "code");
    }

    #[test]
    fn image_inside_paragraph_gets_alt_and_url() {
        let content = "text ![shot](a.png) more\n";
        let extracted = extract(content);
        assert_eq!(extracted.images[0].url, "a.png");
        assert_eq!(extracted.images[0].alt, "shot");
    }

    #[test]
    fn plantuml_classifies_as_diagram() {
        let content = "```plantuml\n@startuml\nA -> B\n@enduml\n```\n";
        let extracted = extract(content);
        assert_eq!(extracted.blocks[0].kind, "plantuml");
    }

    #[test]
    fn heading_context_is_captured() {
        let content = "# Rules\n\n## Export\n\n```mermaid\nflowchart TD\n```\n";
        let extracted = extract(content);
        assert_eq!(extracted.blocks[0].heading, "Export");
    }

    #[test]
    fn text_flat_joins_rows() {
        let table = TableData {
            name: "t".into(),
            cols: vec!["papel".into(), "acao".into()],
            rows: vec![vec!["admin".into(), "allow".into()]],
        };
        let flat = table_text_flat(&table);
        assert!(flat.contains("papel acao"));
        assert!(flat.contains("admin allow"));
        assert_eq!(row_json(&table, &table.rows[0]), "papel=admin acao=allow");
    }

    #[test]
    fn multiline_cells_do_not_panic() {
        let content = "| a | b |\n|---|---|\n| `x` | y |\n";
        let extracted = extract(content);
        assert_eq!(extracted.tables.len(), 1);
    }

    #[test]
    fn mermaid_nodes_and_edges_are_parsed() {
        let content = "```mermaid\nflowchart LR\n  A[auth] -->|token| B[db]\n  B --> C\n```\n";
        let extracted = extract(content);
        let block = &extracted.blocks[0];
        assert_eq!(block.nodes.len(), 3);
        assert!(block
            .nodes
            .iter()
            .any(|node| node.id == "A" && node.label == "auth"));
        assert_eq!(block.edges.len(), 2);
        assert_eq!(block.edges[0].src, "A");
        assert_eq!(block.edges[0].dst, "B");
        assert_eq!(block.edges[0].label, "token");
        assert_eq!(block.edges[1].src, "B");
        assert_eq!(block.edges[1].dst, "C");
    }

    #[test]
    fn mermaid_dash_label_edge_is_parsed() {
        let (nodes, edges) = parse_graph("A -- uses --> B");
        assert_eq!(nodes.len(), 2);
        assert_eq!(edges[0].label, "uses");
    }

    #[test]
    fn non_mermaid_blocks_have_no_graph() {
        let content = "```rust\nA --> B\n```\n";
        let extracted = extract(content);
        assert!(extracted.blocks[0].nodes.is_empty());
        assert!(extracted.blocks[0].edges.is_empty());
    }

    #[test]
    fn comments_and_directives_are_ignored() {
        let (nodes, edges) = parse_graph("flowchart LR\n%% comment\n  A --> B\n");
        assert_eq!(nodes.len(), 2);
        assert_eq!(edges.len(), 1);
    }

    #[test]
    fn paren_and_brace_node_shapes_are_parsed() {
        let (nodes, edges) = parse_graph("A(auth) --> B{db}");
        assert_eq!(edges.len(), 1);
        assert!(nodes
            .iter()
            .any(|node| node.id == "A" && node.label == "auth"));
        assert!(nodes
            .iter()
            .any(|node| node.id == "B" && node.label == "db"));
    }

    #[test]
    fn labeled_arrow_without_pipe_label_is_parsed() {
        let (nodes, edges) = parse_graph("API[api] -- sql --> DB[postgres]");
        assert_eq!(edges[0].label, "sql");
        assert_eq!(nodes.len(), 2);
        assert!(nodes
            .iter()
            .any(|node| node.id == "DB" && node.label == "postgres"));
    }

    #[test]
    fn malformed_lines_are_skipped() {
        let (nodes, edges) = parse_graph("--> B\nA -->\njust text\n  --> x\n");
        assert!(edges.is_empty());
        assert!(nodes.is_empty());
    }

    #[test]
    fn duplicate_node_ids_are_not_repeated() {
        let (nodes, _) = parse_graph("A --> B\nB --> A\nA --> A\n");
        assert_eq!(nodes.len(), 2);
    }

    #[test]
    fn unlabeled_nodes_come_first_then_labels_fill() {
        let (nodes, _) = parse_graph("A --> B\nB[database] --> C\nA[auth]");
        assert_eq!(nodes.len(), 3);
        let b = nodes.iter().find(|node| node.id == "B").expect("B");
        assert_eq!(b.label, "database");
    }

    #[test]
    fn block_text_flat_joins_trimmed_lines() {
        let block = BlockData {
            kind: "mermaid".into(),
            heading: String::new(),
            text: "  flowchart LR\n  A --> B  \n".into(),
            nodes: vec![],
            edges: vec![],
        };
        assert_eq!(block_text_flat(&block), "flowchart LR A --> B");
    }
}
