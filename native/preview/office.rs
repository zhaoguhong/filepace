//! A bounded reading view for modern Office files. Only known XML parts are
//! read, directly from the archive. No extraction, formula/macro execution,
//! embedded objects, external relationships, DTDs or network resources.
use super::{
    text::{CELL_CHARS, COLUMNS, ROWS, SAMPLE, Table},
    *,
};
use crate::file_kind::extension;
use roxmltree::{Document, Node, ParsingOptions};
use std::collections::HashMap;

const PART_BYTES: u64 = 2 * MIB;
const TOTAL_BYTES: u64 = 6 * MIB;
const PARTS: usize = 40;

#[derive(Debug)]
pub struct Office {
    pub parts: Vec<Part>,
    pub clipped: bool,
}

#[derive(Debug)]
pub struct Part {
    pub title: String,
    pub text: String,
    pub table: Option<Table>,
}

struct Package {
    zip: zip::ZipArchive<fs::File>,
    left: u64,
}

impl Package {
    fn xml(&mut self, name: &str) -> Option<String> {
        let file = self.zip.by_name(name).ok()?;
        let limit = self.left.min(PART_BYTES);
        if file.encrypted() || file.size() > limit || file.compressed_size() > PART_BYTES {
            return None;
        }
        let mut xml = String::new();
        file.take(limit + 1).read_to_string(&mut xml).ok()?;
        if xml.len() as u64 > limit {
            return None;
        }
        self.left -= xml.len() as u64;
        Some(xml)
    }

    // Ask the workbook/presentation for its actual display order, including
    // reordered slides and sheets. Never resolve an arbitrary URL or path.
    fn order(&mut self, sheet: bool) -> Option<Vec<(String, String)>> {
        let (dir, root, tag, base) = if sheet {
            ("xl", "workbook", "sheet", "worksheets/sheet")
        } else {
            ("ppt", "presentation", "sldId", "slides/slide")
        };
        let xml = self.xml(&format!("{dir}/{root}.xml"))?;
        let rel = self.xml(&format!("{dir}/_rels/{root}.xml.rels"))?;
        let links = parse(&rel)?;
        let mut names = HashMap::new();
        for r in links
            .descendants()
            .filter(|n| n.has_tag_name("Relationship"))
        {
            if r.attribute("TargetMode") == Some("External") {
                continue;
            }
            let (Some(id), Some(target)) = (r.attribute("Id"), r.attribute("Target")) else {
                continue;
            };
            let target = target.strip_prefix(&format!("/{dir}/")).unwrap_or(target);
            let number = target
                .strip_prefix(base)
                .and_then(|s| s.strip_suffix(".xml"));
            if number.is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())) {
                names.insert(id, target);
            }
        }
        let doc = parse(&xml)?;
        Some(
            doc.descendants()
                .filter(|n| {
                    n.has_tag_name(tag) && n.attribute("state").unwrap_or("visible") == "visible"
                })
                .filter_map(|n| {
                    let id = n
                        .attributes()
                        .find(|a| a.name() == "id" && a.namespace().is_some())?
                        .value();
                    let name = names.get(id)?;
                    Some((
                        n.attribute("name")
                            .unwrap_or("")
                            .chars()
                            .take(128)
                            .collect(),
                        format!("{dir}/{name}"),
                    ))
                })
                .take(PARTS + 1)
                .collect(),
        )
    }
}

fn parse(xml: &str) -> Option<Document<'_>> {
    Document::parse_with_options(
        xml,
        ParsingOptions {
            nodes_limit: 80_000,
            ..Default::default()
        },
    )
    .ok()
}

fn paragraphs(doc: &Document, remaining: &mut usize, clipped: &mut bool) -> String {
    let mut out = String::new();
    for node in doc.descendants().filter(|n| n.is_element()) {
        let value = match node.tag_name().name() {
            "t" => node.text().unwrap_or(""),
            "tab" => "\t",
            "br" | "cr" => "\n",
            "p" if !out.is_empty() => "\n",
            _ => continue,
        };
        if value.len() > *remaining {
            out.push_str(&value[..value.floor_char_boundary(*remaining)]);
            *remaining = 0;
            *clipped = true;
            break;
        }
        out.push_str(value);
        *remaining -= value.len();
    }
    out
}

fn strings(n: Node) -> String {
    n.descendants()
        .filter(|n| n.has_tag_name("t"))
        .filter_map(|n| n.text())
        .flat_map(str::chars)
        .take(CELL_CHARS + 1)
        .collect()
}

fn column(reference: &str) -> Option<usize> {
    let mut result = 0usize;
    for c in reference.bytes().take_while(u8::is_ascii_uppercase) {
        result = result
            .saturating_mul(26)
            .saturating_add((c - b'A' + 1) as usize);
    }
    result.checked_sub(1)
}

fn sheet(doc: &Document, shared: &[String], remaining: &mut usize) -> Table {
    let mut table = Table::default();
    for r in doc
        .descendants()
        .filter(|n| n.has_tag_name("row") && !matches!(n.attribute("hidden"), Some("1" | "true")))
    {
        if table.rows.len() == ROWS || *remaining == 0 {
            table.clipped = true;
            break;
        }
        let mut row = Vec::new();
        for c in r.children().filter(|n| n.has_tag_name("c")) {
            let col = c.attribute("r").and_then(column).unwrap_or(row.len());
            if col >= COLUMNS || col < row.len() {
                table.clipped = true;
                continue;
            }
            row.resize(col, String::new());
            let raw = c
                .children()
                .find(|n| n.has_tag_name("v"))
                .and_then(|v| v.text())
                .unwrap_or("");
            let mut value = match c.attribute("t") {
                Some("s") => raw
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| shared.get(i))
                    .cloned()
                    .unwrap_or_else(|| {
                        table.clipped = true;
                        "…".into()
                    }),
                Some("inlineStr") => strings(c),
                Some("b") => if raw == "1" { "TRUE" } else { "FALSE" }.into(),
                _ => raw.chars().take(CELL_CHARS + 1).collect(),
            };
            let end = value
                .char_indices()
                .nth(CELL_CHARS)
                .map_or(value.len(), |(i, _)| i)
                .min(value.floor_char_boundary(*remaining));
            if end < value.len() {
                value.truncate(end);
                value.push('…');
                table.clipped = true;
            }
            *remaining = remaining.saturating_sub(value.len());
            row.push(value);
        }
        if !row.is_empty() {
            table.rows.push(row);
        }
    }
    table
}

pub(super) fn read(path: &Path) -> Option<Office> {
    let ext = extension(path);
    if !matches!(
        ext.as_str(),
        "docx" | "docm" | "dotx" | "pptx" | "pptm" | "ppsx" | "xlsx" | "xlsm"
    ) {
        return None;
    }
    let file = open_regular(path).ok()?;
    if file.metadata().ok()?.len() > 64 * MIB {
        return None;
    }
    let zip = zip::ZipArchive::new(file).ok()?;
    if zip.len() > 16_384 {
        return None;
    }
    let mut pack = Package {
        zip,
        left: TOTAL_BYTES,
    };
    let mut result = Office {
        parts: Vec::new(),
        clipped: false,
    };
    let mut remaining = SAMPLE;
    let excel = ext.starts_with("xl");
    let word = ext.starts_with('d');
    let ordered = if word {
        vec![(String::new(), "word/document.xml".to_owned())]
    } else {
        pack.order(excel)?
    };
    let shared = if excel && let Some(xml) = pack.xml("xl/sharedStrings.xml") {
        let doc = parse(&xml)?;
        doc.descendants()
            .filter(|n| n.has_tag_name("si"))
            .map(strings)
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    for (i, (title, part)) in ordered.into_iter().enumerate() {
        if i >= if excel { 8 } else { PARTS } || remaining == 0 {
            result.clipped = true;
            break;
        }
        let Some(xml) = pack.xml(&part) else {
            result.clipped = true;
            continue;
        };
        let Some(doc) = parse(&xml) else {
            result.clipped = true;
            continue;
        };
        if excel {
            let table = sheet(&doc, &shared, &mut remaining);
            result.clipped |= table.clipped;
            result.parts.push(Part {
                title,
                text: String::new(),
                table: Some(table),
            });
        } else if !matches!(doc.root_element().attribute("show"), Some("0" | "false")) {
            let text = paragraphs(&doc, &mut remaining, &mut result.clipped);
            if !text.trim().is_empty() {
                let title = if word {
                    title
                } else {
                    format!("第 {} 页", i + 1)
                };
                result.parts.push(Part {
                    title,
                    text,
                    table: None,
                });
            }
        }
    }
    (!result.parts.is_empty()).then_some(result)
}
