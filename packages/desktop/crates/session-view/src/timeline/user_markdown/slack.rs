//! The editable field always keeps source bytes. Only the rendered bubble expands Slack
//! delimiters to CommonMark, so sending, IME, undo, and copying the prompt stay lossless.
use crate::palette::Pal;
use pulldown_cmark::{Event, Parser, Tag};
use rune::{El, Span};
use rune_kit::markdown::{InputEdit, InputTransform};
use std::ops::Range;

struct Mark {
    range: Range<usize>,
    kind: char,
    width: usize,
}

fn marks(src: &str) -> Vec<Mark> {
    let mut out = Vec::new();
    let mut offset = 0;
    // Use the same block grammar as Rune, including fenced code nested in quotes and lists.
    let mut protected = Parser::new_ext(src, crate::media::parse::md_options())
        .into_offset_iter()
        .filter_map(|(event, range)| match event {
            Event::Code(_) | Event::Start(Tag::CodeBlock(_)) => Some((range, '`')),
            Event::Start(Tag::Link { .. } | Tag::Image { .. }) => Some((range, 'h')),
            _ => None,
        })
        .peekable();
    for raw in src.split_inclusive('\n') {
        let start = offset;
        offset += raw.len();
        let line = raw.trim_end();
        let content = line.trim_start();
        let mut i = line.len() - content.len();
        let digits = content.bytes().take_while(u8::is_ascii_digit).count();
        let prefix = if content.starts_with('>') {
            1
        } else if content.starts_with("• ") {
            '•'.len_utf8()
        } else if content.starts_with("- ") || content.starts_with("* ") {
            1
        } else if (1..=9).contains(&digits) && content[digits..].starts_with(". ") {
            digits + 1
        } else {
            0
        };
        let mut open = Vec::<(char, usize, usize)>::new();
        while i < line.len() {
            while protected.peek().is_some_and(|(r, _)| r.end <= start + i) {
                protected.next();
            }
            if let Some((r, kind)) = protected.peek().filter(|(r, _)| r.start <= start + i) {
                let end = r.end.min(start + line.len());
                out.push(Mark {
                    range: start + i..end,
                    kind: *kind,
                    width: 0,
                });
                i = end - start;
                continue;
            }
            let rest = &line[i..];
            let c = rest.chars().next().unwrap();
            if prefix > 0 && rest.len() == content.len() {
                out.push(Mark {
                    range: start + i..start + i + prefix,
                    kind: c,
                    width: 0,
                });
                i += prefix;
                continue;
            }
            if c == '\\' && rest.as_bytes().get(1).is_some_and(u8::is_ascii_punctuation) {
                i += 2;
                continue;
            }
            if c == 'h'
                && !line[..i]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_alphanumeric)
                && let Some(url) = crate::tools::plain::url_prefix(rest)
            {
                out.push(Mark {
                    range: start + i..start + i + url.len(),
                    kind: 'h',
                    width: 0,
                });
                i += url.len();
                continue;
            }
            if !matches!(c, '*' | '_' | '~') {
                i += c.len_utf8();
                continue;
            }
            let n = rest.bytes().take_while(|&b| b == c as u8).count();
            let after = &rest[n..];
            if n <= 2 {
                let prev = line[..i].chars().next_back();
                let next = after.chars().next();
                if let Some(pos) = open.iter().position(|&(m, w, _)| m == c && w == n)
                    && !prev.is_some_and(char::is_whitespace)
                    && !next.is_some_and(char::is_alphanumeric)
                {
                    let (_, _, from) = open[pos];
                    open.truncate(pos);
                    out.push(Mark {
                        range: start + from..start + i + n,
                        kind: c,
                        width: n,
                    });
                } else if !prev.is_some_and(char::is_alphanumeric)
                    && !next.is_some_and(char::is_whitespace)
                    && !open.iter().any(|&(m, _, _)| m == c)
                {
                    open.push((c, n, i));
                }
            }
            i += n;
        }
    }
    out
}

pub(crate) fn decorate(field: El, src: &str, p: &Pal) -> El {
    let mut spans = Vec::new();
    let mut strikes = Vec::new();
    for m in marks(src) {
        let r = m.range;
        let span = Span::new(r.start, r.end);
        spans.push(match m.kind {
            '`' => span.mono().bg(p.inline_code_bg, 0.0),
            'h' => span.color(p.accent).underline(p.accent),
            '*' if m.width > 0 => span.bold(),
            '_' => span.italic(),
            '~' => {
                strikes.push((r.start + m.width, r.end - m.width, Some(p.muted)));
                span.color(p.muted)
            }
            _ => span.color(p.accent).bold(),
        });
    }
    field.spans(spans).strikes(strikes)
}

pub(super) fn transform() -> InputTransform {
    InputTransform::new(edits)
}

fn edits(src: &str) -> Vec<InputEdit> {
    if !src.contains(['*', '_', '~', '•']) {
        return Vec::new();
    }
    let mut edits = Vec::new();
    for m in marks(src) {
        let r = m.range;
        if m.kind == '•' {
            edits.push(InputEdit::new(r, "-"));
            continue;
        }
        let marker = match (m.kind, m.width) {
            ('*', 1) => "**",
            ('_', 2) => "_",
            ('~', 1) => "~~",
            _ => continue,
        };
        edits.push(InputEdit::new(r.start..r.start + m.width, marker));
        edits.push(InputEdit::new(r.end - m.width..r.end, marker));
    }
    edits
}
