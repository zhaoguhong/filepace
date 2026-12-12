//! Bounded, read-only text decoding shared by column excerpts and Space.
use super::*;
use crate::file_kind::extension;
use encoding_rs::{Encoding, GB18030, UTF_8};

pub const SAMPLE: usize = 64 * 1024;
const COPY: usize = 4 * 1024 * 1024;
pub(super) const ROWS: usize = 80;
pub(super) const COLUMNS: usize = 16;
pub(super) const CELL_CHARS: usize = 256;

#[derive(Debug)]
pub struct Source {
    pub text: String,
    pub encoding: &'static str,
    pub truncated: bool,
    pub full_text: Option<String>,
    pub formatted: Option<Formatted>,
}

#[derive(Debug)]
pub enum Formatted {
    Markdown,
    Json(String),
    Table(Table),
}

#[derive(Debug, Default)]
pub struct Table {
    pub rows: Vec<Vec<String>>,
    pub clipped: bool,
}

// When a limit cuts a multibyte character, keep the last complete scalar.
// An invalid sequence inside the sample is not a valid UTF-8 prefix.
fn decode(raw: &[u8], partial: bool, legacy: bool) -> Option<(String, &'static str)> {
    let (encoding, bom) = Encoding::for_bom(raw).unwrap_or((UTF_8, 0));
    let bytes = &raw[bom..];
    let (s, name) = if encoding == UTF_8 {
        match std::str::from_utf8(bytes) {
            Ok(s) => (s.to_owned(), "UTF-8"),
            Err(e) if partial && e.error_len().is_none() => (
                std::str::from_utf8(&bytes[..e.valid_up_to()])
                    .ok()?
                    .to_owned(),
                "UTF-8",
            ),
            Err(_) if legacy && bom == 0 => {
                let result = (0..=if partial { 3 } else { 0 }).find_map(|n| {
                    GB18030.decode_without_bom_handling_and_without_replacement(
                        bytes.get(..bytes.len().checked_sub(n)?)?,
                    )
                })?;
                (result.into_owned(), "GB18030")
            }
            Err(_) => return None,
        }
    } else {
        let result = (0..=if partial { 3 } else { 0 }).find_map(|n| {
            encoding.decode_without_bom_handling_and_without_replacement(
                bytes.get(..bytes.len().checked_sub(n)?)?,
            )
        })?;
        (result.into_owned(), encoding.name())
    };
    if s.chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r' | '\x0c' | '\x1b'))
    {
        return None;
    }
    Some((s, name))
}

pub(super) fn excerpt(path: &Path) -> Option<String> {
    let bytes = read(path, 2048).ok()?;
    let (s, _) = decode(&bytes[..bytes.len().min(2048)], bytes.len() > 2048, true)?;
    let text = s.trim().chars().take(420).collect::<String>();
    (!text.is_empty()).then_some(text)
}

fn read(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let file = open_regular(path)?;
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}

pub(super) fn source(path: &Path, kind: Kind, len: u64) -> Result<Option<Source>, String> {
    let limit = if len <= COPY as u64 { COPY } else { SAMPLE };
    let raw = read(path, limit)?;
    let partial = raw.len() > limit;
    let Some((all, encoding)) = decode(&raw[..raw.len().min(limit)], partial, kind.is_text())
    else {
        return Ok(None);
    };
    let truncated = partial || all.len() > SAMPLE;
    let text = all[..all.floor_char_boundary(SAMPLE)].to_owned();
    let formatted = match kind {
        Kind::Markdown if !text.is_empty() => Some(Formatted::Markdown),
        Kind::Table => delimited(&text, if extension(path) == "tsv" { '\t' } else { ',' })
            .map(Formatted::Table),
        Kind::Code if !truncated && extension(path) == "json" => {
            // Do not reserialize user data (which could round numbers or
            // reorder keys). Pretty-print only by inserting whitespace.
            pretty_json(&text).map(Formatted::Json)
        }
        _ => None,
    };
    Ok(Some(Source {
        text,
        encoding,
        full_text: (!partial).then_some(all),
        truncated,
        formatted,
    }))
}

fn pretty_json(text: &str) -> Option<String> {
    serde_json::from_str::<serde::de::IgnoredAny>(text).ok()?;
    let mut out = String::new();
    let (mut string, mut escape, mut level) = (false, false, 0usize);
    let newline = |s: &mut String, n: usize| {
        s.push('\n');
        s.push_str(&"  ".repeat(n));
    };
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if out.len() > SAMPLE || level > 64 {
            return None;
        }
        if string {
            out.push(ch);
            if ch == '"' && !escape {
                string = false;
            }
            escape = ch == '\\' && !escape;
            continue;
        }
        match ch {
            '"' => {
                string = true;
                out.push(ch);
            }
            '{' | '[' => {
                out.push(ch);
                while chars.peek().is_some_and(|c| c.is_ascii_whitespace()) {
                    chars.next();
                }
                if matches!((ch, chars.peek()), ('{', Some('}')) | ('[', Some(']'))) {
                    out.push(chars.next()?);
                } else {
                    level += 1;
                    newline(&mut out, level);
                }
            }
            '}' | ']' => {
                level = level.checked_sub(1)?;
                newline(&mut out, level);
                out.push(ch);
            }
            ',' => {
                out.push(ch);
                newline(&mut out, level);
            }
            ':' => out.push_str(": "),
            c if !c.is_ascii_whitespace() => out.push(c),
            _ => {}
        }
    }
    (out != text && out.len() <= SAMPLE).then_some(out)
}

// Preserve commas, line breaks and escaped quotes within quoted CSV fields.
// Leave malformed input in source mode instead of showing misaligned columns.
fn delimited(text: &str, separator: char) -> Option<Table> {
    let mut table = Table::default();
    let mut row = Vec::new();
    let mut field = String::new();
    let (mut quoted, mut closed) = (false, false);
    let mut chars = text.chars().peekable();
    loop {
        let ch = chars.next();
        if quoted {
            match ch? {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    field.push('"');
                }
                '"' => {
                    quoted = false;
                    closed = true;
                }
                other => field.push(other),
            }
            continue;
        }
        match ch {
            Some('"') if field.is_empty() && !closed => quoted = true,
            Some(c) if c != separator && c != '\n' && c != '\r' => {
                if closed || c == '"' {
                    return None;
                }
                field.push(c);
            }
            _ => {
                if ch.is_none() && field.is_empty() && row.is_empty() && !closed {
                    break;
                }
                if row.len() < COLUMNS {
                    if let Some((i, _)) = field.char_indices().nth(CELL_CHARS) {
                        field.truncate(i);
                        field.push('…');
                        table.clipped = true;
                    }
                    row.push(std::mem::take(&mut field));
                } else {
                    field.clear();
                    table.clipped = true;
                }
                closed = false;
                if ch == Some(separator) {
                    continue;
                }
                if ch == Some('\r') && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                table.rows.push(std::mem::take(&mut row));
                if table.rows.len() == ROWS {
                    table.clipped |= chars.peek().is_some();
                    break;
                }
                if ch.is_none() {
                    break;
                }
            }
        }
    }
    table.rows.iter().any(|r| r.len() > 1).then_some(table)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn utf16_legacy_and_split_multibyte_text() {
        let text = "你好，Filepace\n🌏";
        let utf16 = std::iter::once(0xfeffu16)
            .chain(text.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        assert_eq!(decode(&utf16, false, true).unwrap().0, text);
        assert_eq!(
            decode(&utf16[..utf16.len() - 2], true, true).unwrap().0,
            "你好，Filepace\n"
        );
        let (raw, _, _) = GB18030.encode("文件预览");
        assert_eq!(
            decode(&raw, false, true).unwrap(),
            ("文件预览".into(), "GB18030")
        );
        assert!(decode(&raw, false, false).is_none());
        assert!(decode(b"\0\x01\x02", false, true).is_none());
        assert_eq!(
            decode(&text.as_bytes()[..text.len() - 1], true, true)
                .unwrap()
                .0,
            "你好，Filepace\n"
        );
    }
    #[test]
    fn table_quotes_and_bounds() {
        let t = delimited("标题,内容,金额\r\n\"a,b\",\"c\"\"d\n行\",47\r\nx,,", ',').unwrap();
        assert_eq!(t.rows[1], ["a,b", "c\"d\n行", "47"]);
        assert_eq!(t.rows[2], ["x", "", ""]);
        assert!(delimited("x,\"abc", ',').is_none());
        let t = delimited(&"a\tb\n".repeat(200), '\t').unwrap();
        assert!(t.clipped && t.rows.len() == ROWS);
    }
    #[test]
    fn json_keeps_original_key_order_numbers_and_escapes() {
        let s = r#"{"z":123456789012345678901234,"a":["a\"b",{},true]}"#;
        let t = pretty_json(s).unwrap();
        assert!(t.starts_with("{\n  \"z\": 123456789012345678901234,"));
        assert_eq!(t.replace([' ', '\n'], ""), s);
        assert!(pretty_json("{]").is_none());
    }
    #[test]
    fn sample_and_copy_have_independent_bounds() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.md");
        let data = "  第一行\n\t第二行\r\n".repeat(4600);
        fs::write(&path, &data).unwrap();
        let doc = source(&path, Kind::Markdown, data.len() as u64)
            .unwrap()
            .unwrap();
        assert!(doc.truncated && !doc.text.contains('�'));
        assert_eq!(doc.full_text.as_deref(), Some(data.as_str()));
        let data = "影".repeat(COPY / 3 + 2);
        fs::write(&path, &data).unwrap();
        let doc = source(&path, Kind::Markdown, data.len() as u64)
            .unwrap()
            .unwrap();
        assert!(doc.truncated && doc.full_text.is_none() && !doc.text.contains('�'));
    }
}
