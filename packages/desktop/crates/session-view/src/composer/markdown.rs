//! Live Markdown source styling, list editing, and full `rune_kit::Markdown` preview for the Rune composer.

use std::ops::Range;

use rune::{Color, El, Key, KeyEvent, Mods, Span, TextEdit, Tx, col, el, icon};
use rune_kit::Markdown;
use rune_markdown::{Event, Tag};
use rune_theme_opencode::icons as ic;

use super::ComposerHost;
use crate::focus::FocusExt;
use crate::palette::Pal;

const MAX_MARKDOWN_BYTES: usize = 65_536;

/// Rune's built-in concealed font-size sentinel (`rune_text_types::HIDDEN_SIZE`).
const HIDDEN_SIZE: f32 = 1e-3;

type StrikeSpan = (usize, usize, Option<Color>);

/// How the source is drawn. Offsets are into the buffer, which keeps the Markdown as typed.
#[derive(Default)]
struct Decorations {
    spans: Vec<Span>,
    strikes: Vec<StrikeSpan>,
    /// List markers drawn as `•`.
    bullets: Vec<Range<usize>>,
}

fn inside_code_block(text: &str, at: usize) -> bool {
    crate::media::parse::markdown_parser(text)
        .into_offset_iter()
        .any(|(event, range)| matches!(event, Event::Start(Tag::CodeBlock(_))) && range.start < at && at <= range.end)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ListPrefix {
    Bullet { indent: String, marker: char, task: bool },
    Ordered { indent: String, next: u64 },
}

fn parse_list_prefix(line: &str) -> Option<(usize, ListPrefix)> {
    let indent_len = line.len() - line.trim_start_matches([' ', '\t']).len();
    let indent = line[..indent_len].to_owned();
    let rest = &line[indent_len..];
    if let Some(marker @ ('-' | '*' | '+')) = rest.chars().next()
        && let Some(after) = rest[1..].strip_prefix(' ')
    {
        let task = ["[ ] ", "[x] ", "[X] "].iter().any(|t| after.starts_with(t));
        let len = indent_len + 2 + if task { 4 } else { 0 };
        return Some((len, ListPrefix::Bullet { indent, marker, task }));
    }
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=9).contains(&digits) && rest[digits..].starts_with(". ") {
        let num = rest[..digits].parse::<u64>().ok()?;
        return Some((
            indent_len + digits + 2,
            ListPrefix::Ordered { indent, next: num.saturating_add(1) },
        ));
    }
    None
}

/// The list item a lone caret is in: its line, where its text starts, and its marker.
fn item_at_caret(edit: &TextEdit) -> Option<(Range<usize>, usize, ListPrefix)> {
    let (start, end) = edit.range();
    if edit.is_composing() || start != end || !edit.text.is_char_boundary(end) {
        return None;
    }
    let line_start = edit.text[..end].rfind('\n').map_or(0, |i| i + 1);
    let line_end = edit.text[end..].find('\n').map_or(edit.text.len(), |i| end + i);
    let (prefix_len, prefix) = parse_list_prefix(&edit.text[line_start..line_end])?;
    let content_start = line_start + prefix_len;
    (end >= content_start && !inside_code_block(&edit.text, content_start))
        .then_some((line_start..line_end, content_start, prefix))
}

/// A new line inside a list starts the next item, or ends the list from an empty one. Returns
/// `false` outside a list, leaving the newline to the caller.
pub fn continue_list(edit: &mut TextEdit) -> bool {
    let Some((line, content_start, prefix)) = item_at_caret(edit) else {
        return false;
    };
    if edit.text[content_start..line.end].trim().is_empty() {
        edit.set_selection(line.start, line.end);
        edit.insert("");
        return true;
    }
    edit.insert(&match prefix {
        ListPrefix::Bullet { indent, marker, task: true } => format!("\n{indent}{marker} [ ] "),
        ListPrefix::Bullet { indent, marker, task: false } => format!("\n{indent}{marker} "),
        ListPrefix::Ordered { indent, next } => format!("\n{indent}{next}. "),
    });
    true
}

/// Backspace at the start of a list item's text removes its whole marker.
pub(super) fn backspace_marker(edit: &mut TextEdit, ev: &KeyEvent) -> bool {
    if ev.key != Key::Backspace || ev.mods != Mods::default() {
        return false;
    }
    let Some((line, content_start, _)) = item_at_caret(edit) else {
        return false;
    };
    if edit.range().1 != content_start {
        return false;
    }
    edit.set_selection(line.start, content_start);
    edit.insert("");
    true
}

/// Whether the composer `scope` shows its rendered preview: never in shell mode or while empty.
pub(super) fn previewing<S: ComposerHost>(s: &S, scope: &str) -> bool {
    !s.composer_shell_mode() && !s.composer_edit().text.trim().is_empty() && s.composer_markdown_preview(scope)
}

/// Leaves the preview for the editor, with the caret at the end.
fn resume_editing<S: ComposerHost>(s: &mut S, scope: &str, tx: &mut Tx) {
    s.composer_set_markdown_preview(scope, false, tx);
    let e = s.composer_edit_mut();
    let end = e.text.len();
    e.set_selection(end, end);
    e.focused = true;
    tx.focus("prompt", false);
}

/// Toolbar icon button that toggles between live Markdown editing and rendered `rune_kit::Markdown` preview.
pub(crate) fn preview_button<S: ComposerHost>(p: &Pal, scope: &str, active: bool) -> El {
    let label = if active {
        opencode_i18n::t!("rune.composer.markdown.edit")
    } else {
        opencode_i18n::t!("rune.composer.markdown.preview")
    };
    let glyph = if active { &ic::EDIT } else { &ic::OUTLINE_EYE };
    let tint = if active { p.accent } else { p.icon_muted };
    let scope = scope.to_owned();
    el().key("composer-preview-toggle")
        .role("button")
        .label_static(label)
        .help(label)
        .help_above()
        .size(28.0, 28.0)
        .mr(2.0)
        .radius(6.0)
        .center()
        .hover(p.hover)
        .press(p.pressed)
        .focus_inset(p)
        .on_press(move |s: &mut S, tx: &mut Tx| {
            if s.composer_markdown_preview(&scope) {
                resume_editing(s, &scope, tx);
            } else {
                s.composer_set_markdown_preview(&scope, true, tx);
                tx.focus("composer-preview", false);
            }
            tx.instant();
        })
        .child(icon(glyph, 16.0).color(tint))
}

/// Renders the composer draft with `rune_kit::Markdown` using the same dialect and compact style
/// as user message bubbles. Pressing Escape returns to editing.
pub(crate) fn preview_view<S: ComposerHost>(
    p: &Pal,
    src: &str,
    scope: &str,
    min_editor_h: f32,
    scrollbar: f32,
) -> El {
    let width = (crate::style::dock_w() - 16.0 - (12.0 - scrollbar) - scrollbar).max(120.0);
    let style = crate::style::user_markdown_style(p, p.text, width)
        .math_scale(crate::scroller::device_scale());
    let kit = crate::palette::kit(p);
    let rendered = rune_kit::math::collect("composer-preview", || {
        Markdown::new(src)
            .dialect(crate::user_markdown::DIALECT)
            .copy_source(true)
            .autolink_code(true)
            .style(style)
            .selectable(true)
            .scroll_wide(true)
            .build(&kit)
    });
    let scope = scope.to_owned();
    col()
        .key("composer-preview")
        .tab_index(0)
        .w_full()
        .min_h(min_editor_h)
        .pl(16.0)
        .pr(12.0 - scrollbar)
        .pt(16.0)
        .pb(8.0)
        .on_key(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            if ev.key != Key::Escape {
                return false;
            }
            resume_editing(s, &scope, tx);
            tx.instant();
            true
        })
        .child(rendered)
}

/// Style source ranges without rewriting the editor buffer or its selection offsets.
pub(super) fn decorate_prompt(field: El, edit: &TextEdit, p: &Pal) -> El {
    let src = &edit.text;
    if src.len() > MAX_MARKDOWN_BYTES {
        return field;
    }
    let pills: Vec<Range<usize>> = edit.pills().map(|(r, _)| r).collect();
    let selection = edit.focused.then(|| {
        let (a, b) = edit.range();
        a..b
    });
    let drawn = prompt_decorations(src, &pills, selection.as_ref(), p);
    field
        .replace_ranges(drawn.bullets.into_iter().map(|r| (r, "•")))
        .spans(drawn.spans)
        .strikes(drawn.strikes)
}

fn overlaps_any(range: &Range<usize>, pills: &[Range<usize>]) -> bool {
    pills.iter().any(|pill| pill.start < range.end && range.start < pill.end)
}

fn selection_inside(range: &Range<usize>, selection: Option<&Range<usize>>) -> bool {
    selection.is_some_and(|sel| {
        if sel.start == sel.end {
            sel.start > range.start && sel.start < range.end
        } else {
            sel.start < range.end && sel.end > range.start
        }
    })
}

fn dim_marker(spans: &mut Vec<Span>, start: usize, end: usize, faint: Color) {
    if end > start {
        spans.push(Span::new(start, end).color(faint));
    }
}

fn dim_symmetric_delimiters(spans: &mut Vec<Span>, src: &str, range: &Range<usize>, byte: u8, faint: Color) {
    let bytes = src.as_bytes();
    let mut open_end = range.start;
    while open_end < range.end && bytes[open_end] == byte {
        open_end += 1;
    }
    let mut close_start = range.end;
    while close_start > open_end && bytes[close_start - 1] == byte {
        close_start -= 1;
    }
    dim_marker(spans, range.start, open_end, faint);
    dim_marker(spans, close_start, range.end, faint);
}

fn decorate_inline_code(
    spans: &mut Vec<Span>,
    src: &str,
    range: &Range<usize>,
    selection: Option<&Range<usize>>,
    p: &Pal,
) {
    let bytes = src.as_bytes();
    let mut open_end = range.start;
    while open_end < range.end && bytes[open_end] == b'`' {
        open_end += 1;
    }
    let mut close_start = range.end;
    while close_start > open_end && bytes[close_start - 1] == b'`' {
        close_start -= 1;
    }
    if open_end >= close_start {
        spans.push(Span::new(range.start, range.end).mono().bg(p.inline_code_bg, 3.0));
        return;
    }
    if selection_inside(range, selection) {
        spans.push(Span::new(range.start, range.end).mono().bg(p.inline_code_bg, 0.0));
        dim_marker(spans, range.start, open_end, p.faint);
        dim_marker(spans, close_start, range.end, p.faint);
        return;
    }
    spans.push(Span::new(range.start, open_end).size(HIDDEN_SIZE).color(Color::TRANSPARENT));
    spans.push(Span::new(open_end, close_start).mono().bg(p.inline_code_bg, 3.0));
    spans.push(Span::new(close_start, range.end).size(HIDDEN_SIZE).color(Color::TRANSPARENT));
}

fn decorate_link_or_image(spans: &mut Vec<Span>, src: &str, range: &Range<usize>, p: &Pal) {
    let slice = &src[range.clone()];
    let open_len = if slice.starts_with("![") {
        2
    } else if slice.starts_with('[') {
        1
    } else {
        spans.push(Span::new(range.start, range.end).color(p.accent).underline(p.accent));
        return;
    };
    let Some(mid) = slice.rfind("](") else {
        spans.push(Span::new(range.start, range.end).color(p.accent).underline(p.accent));
        return;
    };
    let label_start = range.start + open_len;
    let label_end = range.start + mid;
    let url_start = label_end + 2;
    let url_end = range.end.saturating_sub(1);
    dim_marker(spans, range.start, label_start, p.faint);
    if label_end > label_start {
        spans.push(Span::new(label_start, label_end).color(p.accent).underline(p.accent));
    }
    dim_marker(spans, label_end, url_start, p.faint);
    if url_end > url_start {
        spans.push(Span::new(url_start, url_end).color(p.muted));
    }
    dim_marker(spans, url_end, range.end, p.faint);
}

fn decorate_heading_marker(spans: &mut Vec<Span>, src: &str, range: &Range<usize>, faint: Color) {
    let bytes = src.as_bytes();
    let mut i = range.start;
    while i < range.end && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    let hash_start = i;
    while i < range.end && bytes[i] == b'#' {
        i += 1;
    }
    if i == hash_start {
        return;
    }
    while i < range.end && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    dim_marker(spans, range.start, i, faint);
}

fn decorate_list_item_marker(drawn: &mut Decorations, src: &str, range: &Range<usize>, pills: &[Range<usize>], p: &Pal) {
    let item = &src[range.clone()];
    let start = range.start + (item.len() - item.trim_start_matches([' ', '\t']).len());
    let bytes = &src.as_bytes()[start..range.end];
    let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    let len = if digits > 0 { digits + 1 } else { 1 };
    let marker = start..(start + len).min(range.end);
    // The marker is one byte past its digits and only takes effect once a space follows it.
    if overlaps_any(&marker, pills) || !matches!(bytes.get(len), Some(b' ' | b'\t')) {
        return;
    }
    drawn.spans.push(Span::new(marker.start, marker.end).color(p.muted));
    if digits == 0 {
        drawn.bullets.push(marker);
    }
}

fn decorate_blockquote_markers(spans: &mut Vec<Span>, src: &str, range: &Range<usize>, faint: Color) {
    let mut offset = range.start;
    for line in src[range.clone()].split('\n') {
        let bytes = line.as_bytes();
        let mut i = 0;
        while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'>' {
            i += 1;
            if i < bytes.len() && bytes[i] == b' ' {
                i += 1;
            }
            dim_marker(spans, offset, offset + i, faint);
        }
        offset += line.len() + 1;
    }
}

fn prompt_decorations(src: &str, pills: &[Range<usize>], selection: Option<&Range<usize>>, p: &Pal) -> Decorations {
    let mut drawn = Decorations::default();
    for (event, range) in crate::media::parse::markdown_parser(src).into_offset_iter() {
        if range.start >= range.end || range.end > src.len() {
            continue;
        }
        // An item's range holds all its text, so a pill in it must not cost the item its marker.
        if matches!(event, Event::Start(Tag::Item)) {
            decorate_list_item_marker(&mut drawn, src, &range, pills, p);
            continue;
        }
        if overlaps_any(&range, pills) {
            continue;
        }
        let Decorations { spans, strikes, .. } = &mut drawn;
        let span = Span::new(range.start, range.end);
        match event {
            Event::Start(Tag::Heading { .. }) => {
                spans.push(span.bold());
                decorate_heading_marker(spans, src, &range, p.faint);
            }
            Event::Start(Tag::Strong) => {
                spans.push(span.bold());
                let delim = src.as_bytes()[range.start];
                if delim == b'*' || delim == b'_' {
                    dim_symmetric_delimiters(spans, src, &range, delim, p.faint);
                }
            }
            Event::Start(Tag::Emphasis) => {
                spans.push(span.italic());
                let delim = src.as_bytes()[range.start];
                if delim == b'*' || delim == b'_' {
                    dim_symmetric_delimiters(spans, src, &range, delim, p.faint);
                }
            }
            Event::Start(Tag::Strikethrough) => {
                strikes.push((range.start, range.end, Some(p.muted)));
                spans.push(span.color(p.muted));
                dim_symmetric_delimiters(spans, src, &range, b'~', p.faint);
            }
            Event::Start(Tag::Link { .. } | Tag::Image { .. }) => {
                decorate_link_or_image(spans, src, &range, p);
            }
            Event::Code(_) => {
                decorate_inline_code(spans, src, &range, selection, p);
            }
            Event::Start(Tag::CodeBlock(_)) => {
                spans.push(span.mono().bg(p.inline_code_bg, 3.0));
            }
            Event::Start(Tag::BlockQuote(_)) => {
                spans.push(span.color(p.muted).italic());
                decorate_blockquote_markers(spans, src, &range, p.faint);
            }
            Event::TaskListMarker(checked) => {
                let tint = if checked { p.accent } else { p.muted };
                spans.push(span.mono().color(tint));
            }
            Event::Rule => {
                spans.push(span.color(p.faint));
            }
            _ => {}
        }
    }

    drawn
}
