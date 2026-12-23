//! Names shown on a single line.

use std::borrow::Cow;

/// `s` with every control character (newline, tab, CR, ...) shown as a space, so a file name
/// holding one stays on its row. Official `packages/gui-plugins/src/file/pierre-tree.tsx:97`
/// (and `list.tsx:201` `whitespace-nowrap`) gets this from CSS `white-space: nowrap`.
/// Borrows `s` when it has none.
pub fn one_line(s: &str) -> Cow<'_, str> {
    if s.chars().any(char::is_control) {
        Cow::Owned(s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect())
    } else {
        Cow::Borrowed(s)
    }
}

/// Line-break characters that split a text run onto multiple lines in Parley / Unicode UAX #14.
pub fn is_line_break(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}')
}

fn is_non_space_ws(c: char) -> bool {
    is_line_break(c) || (c.is_whitespace() && c != ' ')
}

/// Collapses runs of whitespace (tabs, line breaks, repeated spaces) into single spaces.
pub fn collapse_inline_whitespace(s: &str) -> String {
    if !s.contains(is_non_space_ws) && !s.contains("  ") {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut in_space = false;
    for ch in s.chars() {
        if is_line_break(ch) || ch.is_whitespace() {
            if !in_space {
                out.push(' ');
                in_space = true;
            }
        } else {
            out.push(ch);
            in_space = false;
        }
    }
    out
}

/// Normalizes a display title onto a single line: trims outer whitespace, collapses any embedded
/// line breaks or non-space whitespace to single spaces, and falls back to `fallback` when blank.
pub fn single_line_title<'a>(raw: &'a str, fallback: &'a str) -> Cow<'a, str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        Cow::Borrowed(fallback)
    } else if trimmed.contains(is_non_space_ws) {
        Cow::Owned(collapse_inline_whitespace(trimmed))
    } else {
        Cow::Borrowed(trimmed)
    }
}
