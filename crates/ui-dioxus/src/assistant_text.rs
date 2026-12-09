//! The small, safe renderer of the assistant's answers: the text becomes blocks that the
//! panel draws as plain elements ([`crate::ui::assistant`]). No library, no HTML, no
//! link: a URL stays plain text, a `|` table stays plain lines.
//!
//! Understood: paragraphs (blank lines between them, their line breaks kept), `-` and
//! `*` bullets, `1.` lists, `#` lines as bold lines, `**bold**`, `` `code` `` and fenced
//! blocks (```` ``` ````, also one still open while the answer streams). Anything else
//! is text.

/// A piece of a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Span {
    /// Plain text.
    Plain(String),
    /// `**bold**`.
    Bold(String),
    /// `` `code` ``, in mono on the well.
    Code(String),
}

/// A block of an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// A paragraph; its line breaks are kept (`\n` inside the spans).
    Paragraph(Vec<Span>),
    /// A `#` line, drawn as a bold line.
    Heading(Vec<Span>),
    /// `-` or `*` items.
    Bullets(Vec<Vec<Span>>),
    /// `1.` items.
    Numbered(Vec<Vec<Span>>),
    /// A fenced block, as typed (with its Copy button).
    Code(String),
}

/// The block being built from the lines read so far.
enum Open {
    None,
    Paragraph(Vec<String>),
    Bullets(Vec<String>),
    Numbered(Vec<String>),
    Code(Vec<String>),
}

/// Cuts `text` into blocks.
pub fn blocks(text: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut open = Open::None;
    for line in text.lines() {
        if let Open::Code(lines) = &mut open {
            if line.trim_start().starts_with("```") {
                out.push(Block::Code(lines.join("\n")));
                open = Open::None;
            } else {
                lines.push(line.to_string());
            }
            continue;
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            close(
                &mut out,
                std::mem::replace(&mut open, Open::Code(Vec::new())),
            );
            continue;
        }
        if trimmed.is_empty() {
            close(&mut out, std::mem::replace(&mut open, Open::None));
            continue;
        }
        if let Some(heading) = heading(trimmed) {
            close(&mut out, std::mem::replace(&mut open, Open::None));
            out.push(Block::Heading(spans(heading)));
            continue;
        }
        if let Some(item) = bullet(trimmed) {
            match &mut open {
                Open::Bullets(items) => items.push(item.to_string()),
                _ => close(
                    &mut out,
                    std::mem::replace(&mut open, Open::Bullets(vec![item.to_string()])),
                ),
            }
            continue;
        }
        if let Some(item) = numbered(trimmed) {
            match &mut open {
                Open::Numbered(items) => items.push(item.to_string()),
                _ => close(
                    &mut out,
                    std::mem::replace(&mut open, Open::Numbered(vec![item.to_string()])),
                ),
            }
            continue;
        }
        let indented = line.len() > trimmed.len();
        match &mut open {
            // An indented line goes on with the item above it.
            Open::Bullets(items) | Open::Numbered(items) if indented => {
                if let Some(last) = items.last_mut() {
                    last.push('\n');
                    last.push_str(trimmed);
                }
            }
            Open::Paragraph(lines) => lines.push(line.to_string()),
            _ => close(
                &mut out,
                std::mem::replace(&mut open, Open::Paragraph(vec![line.to_string()])),
            ),
        }
    }
    close(&mut out, open);
    out
}

/// Ends the block being built.
fn close(out: &mut Vec<Block>, open: Open) {
    match open {
        Open::None => {}
        Open::Paragraph(lines) => out.push(Block::Paragraph(spans(&lines.join("\n")))),
        Open::Bullets(items) => out.push(Block::Bullets(
            items.iter().map(|item| spans(item)).collect(),
        )),
        Open::Numbered(items) => out.push(Block::Numbered(
            items.iter().map(|item| spans(item)).collect(),
        )),
        // A block still open while the answer streams shows as it is so far.
        Open::Code(lines) => out.push(Block::Code(lines.join("\n"))),
    }
}

/// The text of a `#` to `######` line.
fn heading(line: &str) -> Option<&str> {
    let hashes = line.chars().take_while(|c| *c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    line[hashes..].strip_prefix(' ').map(str::trim)
}

/// The text of a `-` or `*` item.
fn bullet(line: &str) -> Option<&str> {
    line.strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .map(str::trim_start)
}

/// The text of a `1.` item (up to three digits).
fn numbered(line: &str) -> Option<&str> {
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 || digits > 3 {
        return None;
    }
    line[digits..].strip_prefix(". ").map(str::trim_start)
}

/// Cuts a line into plain, `**bold**` and `` `code` `` spans. A marker without its pair
/// stays as typed.
pub fn spans(text: &str) -> Vec<Span> {
    let mut out = Vec::new();
    let mut plain = String::new();
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('`')
            && let Some(end) = after.find('`')
            && end > 0
        {
            flush(&mut out, &mut plain);
            out.push(Span::Code(after[..end].to_string()));
            rest = &after[end + 1..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("**")
            && let Some(end) = after.find("**")
            && end > 0
        {
            flush(&mut out, &mut plain);
            out.push(Span::Bold(after[..end].to_string()));
            rest = &after[end + 2..];
            continue;
        }
        let mut chars = rest.chars();
        if let Some(c) = chars.next() {
            plain.push(c);
        }
        rest = chars.as_str();
    }
    flush(&mut out, &mut plain);
    out
}

/// Ends the plain span being built.
fn flush(out: &mut Vec<Span>, plain: &mut String) {
    if !plain.is_empty() {
        out.push(Span::Plain(std::mem::take(plain)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> Span {
        Span::Plain(text.to_string())
    }

    #[test]
    fn an_answer_becomes_blocks() {
        let text = "## Cause\nLe Pod redémarre : la clé `password` manque.\nVoir **db**.\n\n\
- ExternalSecret payments/db : AccessDenied\n- https://example.com/x reste du texte\n  suite\n\
1. Lire\n2. Corriger\n\n```\nkubectl --context=prod get es -n payments\n```\n| a | b |\n```\nouvert";
        assert_eq!(
            blocks(text),
            vec![
                Block::Heading(vec![plain("Cause")]),
                Block::Paragraph(vec![
                    plain("Le Pod redémarre : la clé "),
                    Span::Code("password".to_string()),
                    plain(" manque.\nVoir "),
                    Span::Bold("db".to_string()),
                    plain("."),
                ]),
                Block::Bullets(vec![
                    vec![plain("ExternalSecret payments/db : AccessDenied")],
                    vec![plain("https://example.com/x reste du texte\nsuite")],
                ]),
                Block::Numbered(vec![vec![plain("Lire")], vec![plain("Corriger")]]),
                Block::Code("kubectl --context=prod get es -n payments".to_string()),
                Block::Paragraph(vec![plain("| a | b |")]),
                Block::Code("ouvert".to_string()),
            ]
        );
    }

    #[test]
    fn a_marker_without_its_pair_stays() {
        assert_eq!(spans("a ` b ** c"), vec![plain("a ` b ** c")]);
        assert_eq!(spans("``"), vec![plain("``")]);
        assert_eq!(spans("<b>x</b>"), vec![plain("<b>x</b>")]);
    }
}
