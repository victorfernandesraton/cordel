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
#[derive(Debug, Clone, PartialEq)]
pub struct BlockData {
    pub kind: String,
    pub heading: String,
    pub text: String,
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
                block = Some(BlockData {
                    kind: classify_block(&lang),
                    heading: heading.clone(),
                    text: String::new(),
                });
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some(data) = block.take() {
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
}
