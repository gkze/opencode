//! Live Markdown source styling, list editing, and full `rune_kit::Markdown` preview for the Rune composer.

use std::borrow::Cow;
use std::cell::RefCell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

use rune::{Color, El, Key, KeyEvent, Span, TextEdit, Tx, col, el, icon};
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
type CacheKey = (u64, usize, Option<(usize, usize)>, u64, [u32; 4], [u32; 4], [u32; 4], [u32; 4]);
type Cached = (CacheKey, Vec<Span>, Vec<StrikeSpan>);

thread_local! {
    static STYLE_CACHE: RefCell<Option<Cached>> = const { RefCell::new(None) };
}

fn color_key(c: Color) -> [u32; 4] {
    [c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()]
}

struct LineScan<'a> {
    offset: usize,
    line: &'a str,
    indent: usize,
    in_fence: bool,
    is_fence: bool,
}

fn scan_markdown_lines(src: &str, mut f: impl FnMut(LineScan<'_>)) {
    let mut offset = 0usize;
    let mut in_fence = false;
    for line in src.split('\n') {
        let is_fence = line.trim_start().starts_with("```");
        if is_fence {
            in_fence = !in_fence;
        }
        let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
        f(LineScan { offset, line, indent, in_fence, is_fence });
        offset += line.len() + 1;
    }
}

/// Normalizes line-leading `• ` bullets back to standard `- ` Markdown lists (outside fenced code
/// blocks) so both `rune_kit::Markdown` preview and sent prompts produce standard GFM lists.
pub fn normalize_bullet_markdown(src: &str) -> Cow<'_, str> {
    if !src.contains('•') {
        return Cow::Borrowed(src);
    }
    let mut out = String::with_capacity(src.len());
    scan_markdown_lines(src, |l| {
        if l.offset > 0 {
            out.push('\n');
        }
        if !l.is_fence && !l.in_fence {
            if let Some(rest) = l.line[l.indent..].strip_prefix("• ") {
                out.push_str(&l.line[..l.indent]);
                out.push_str("- ");
                out.push_str(rest);
                return;
            }
        }
        out.push_str(l.line);
    });
    Cow::Owned(out)
}

fn inside_code_fence(text: &str, before: usize) -> bool {
    let mut in_fence = false;
    scan_markdown_lines(&text[..before], |l| {
        in_fence = l.in_fence;
    });
    in_fence
}

/// Converts line-leading `-` or `*` into a live `• ` bullet when the user presses Space.
fn apply_list_shortcut(edit: &mut TextEdit) -> bool {
    if edit.is_composing() {
        return false;
    }
    let (start, end) = edit.range();
    if start != end || end > edit.text.len() || !edit.text.is_char_boundary(end) {
        return false;
    }
    let line_start = edit.text[..end].rfind('\n').map_or(0, |i| i + 1);
    if inside_code_fence(&edit.text, line_start) {
        return false;
    }
    let prefix = &edit.text[line_start..end];
    let indent = prefix.len() - prefix.trim_start_matches([' ', '\t']).len();
    let marker = &prefix[indent..];
    if marker != "-" && marker != "*" {
        return false;
    }
    let pos = line_start + indent;
    edit.set_selection(pos, pos + 1);
    edit.insert("• ");
    let after = pos + "• ".len();
    edit.set_selection(after, after);
    true
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ListPrefix {
    Bullet { indent: String, task: bool },
    Ordered { indent: String, next: u64 },
}

fn parse_list_prefix(line: &str) -> Option<(usize, ListPrefix)> {
    let indent_len = line.len() - line.trim_start_matches([' ', '\t']).len();
    let indent = line[..indent_len].to_owned();
    let rest = &line[indent_len..];
    for bullet in ["• ", "- ", "* "] {
        if let Some(after) = rest.strip_prefix(bullet) {
            for task in ["[ ] ", "[x] ", "[X] "] {
                if after.starts_with(task) {
                    return Some((
                        indent_len + bullet.len() + task.len(),
                        ListPrefix::Bullet { indent, task: true },
                    ));
                }
            }
            return Some((indent_len + bullet.len(), ListPrefix::Bullet { indent, task: false }));
        }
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

/// Handles Space (`-`/`*` -> `• `), Shift+Return (continue or exit list), and Backspace (remove bullet marker at item start).
pub(crate) fn handle_list_key(edit: &mut TextEdit, ev: &KeyEvent) -> bool {
    if edit.is_composing() {
        return false;
    }
    let is_space = matches!(&ev.key, Key::Text(t) if t == " ")
        && !ev.mods.ctrl
        && !ev.mods.alt
        && !ev.mods.cmd;
    if is_space {
        return apply_list_shortcut(edit);
    }
    let is_shift_enter = ev.key == Key::Enter
        && ev.mods.shift
        && !ev.mods.ctrl
        && !ev.mods.alt
        && !ev.mods.cmd;
    let is_backspace = ev.key == Key::Backspace
        && !ev.mods.shift
        && !ev.mods.ctrl
        && !ev.mods.alt
        && !ev.mods.cmd;
    if !is_shift_enter && !is_backspace {
        return false;
    }
    let (start, end) = edit.range();
    if start != end || end > edit.text.len() || !edit.text.is_char_boundary(end) {
        return false;
    }
    let line_start = edit.text[..end].rfind('\n').map_or(0, |i| i + 1);
    if inside_code_fence(&edit.text, line_start) {
        return false;
    }
    let line_end = edit.text[end..].find('\n').map_or(edit.text.len(), |i| end + i);
    let line = &edit.text[line_start..line_end];
    let Some((prefix_len, kind)) = parse_list_prefix(line) else {
        return false;
    };
    let content_start = line_start + prefix_len;
    if is_backspace {
        if end != content_start {
            return false;
        }
        edit.set_selection(line_start, content_start);
        edit.insert("");
        return true;
    }
    if end < content_start {
        return false;
    }
    if edit.text[content_start..line_end].trim().is_empty() && end == line_end {
        edit.set_selection(line_start, line_end);
        edit.insert("");
        return true;
    }
    let next_marker = match kind {
        ListPrefix::Bullet { indent, task: true } => format!("\n{indent}• [ ] "),
        ListPrefix::Bullet { indent, task: false } => format!("\n{indent}• "),
        ListPrefix::Ordered { indent, next } => format!("\n{indent}{next}. "),
    };
    edit.insert(&next_marker);
    true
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
            let now_active = !s.composer_markdown_preview(&scope);
            s.composer_set_markdown_preview(&scope, now_active, tx);
            if now_active {
                tx.focus("composer-preview", false);
            } else {
                let end = s.composer_edit().text.len();
                let e = s.composer_edit_mut();
                e.set_selection(end, end);
                e.focused = true;
                tx.focus("prompt", false);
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
    let normalized = normalize_bullet_markdown(src);
    let width = (crate::style::dock_w() - 16.0 - (12.0 - scrollbar) - scrollbar).max(120.0);
    let style = crate::style::user_markdown_style(p, p.text, width)
        .math_scale(crate::scroller::device_scale());
    let kit = crate::palette::kit(p);
    let rendered = rune_kit::math::collect("composer-preview", || {
        Markdown::new(normalized.as_ref())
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
            s.composer_set_markdown_preview(&scope, false, tx);
            let end = s.composer_edit().text.len();
            let e = s.composer_edit_mut();
            e.set_selection(end, end);
            e.focused = true;
            tx.focus("prompt", false);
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
    let mut h = DefaultHasher::new();
    src.hash(&mut h);
    let mut ph = DefaultHasher::new();
    for pill in &pills {
        (pill.start, pill.end).hash(&mut ph);
    }
    let key: CacheKey = (
        h.finish(),
        src.len(),
        selection.as_ref().map(|r| (r.start, r.end)),
        ph.finish(),
        color_key(p.muted),
        color_key(p.faint),
        color_key(p.accent),
        color_key(p.inline_code_bg),
    );
    let (spans, strikes) = STYLE_CACHE.with_borrow_mut(|slot| {
        if let Some((k, sp, st)) = slot.as_ref() && *k == key {
            return (sp.clone(), st.clone());
        }
        let (spans, strikes) = prompt_decorations(src, &pills, selection.as_ref(), p);
        *slot = Some((key, spans.clone(), strikes.clone()));
        (spans, strikes)
    });
    field.spans(spans).strikes(strikes)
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
    let Some(mid) = slice.find("](") else {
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

fn decorate_list_item_marker(spans: &mut Vec<Span>, src: &str, range: &Range<usize>, faint: Color) {
    let bytes = src.as_bytes();
    let mut i = range.start;
    while i < range.end && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    if i >= range.end {
        return;
    }
    if matches!(bytes[i], b'-' | b'*' | b'+') {
        i += 1;
    } else if bytes[i].is_ascii_digit() {
        while i < range.end && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i < range.end && matches!(bytes[i], b'.' | b')') {
            i += 1;
        } else {
            return;
        }
    } else {
        return;
    }
    while i < range.end && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    dim_marker(spans, range.start, i, faint);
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

fn decorate_unicode_bullets(
    spans: &mut Vec<Span>,
    src: &str,
    pills: &[Range<usize>],
    p: &Pal,
) {
    if !src.contains('•') {
        return;
    }
    scan_markdown_lines(src, |l| {
        if l.is_fence || l.in_fence {
            return;
        }
        if let Some(after) = l.line[l.indent..].strip_prefix("• ") {
            let bullet_start = l.offset + l.indent;
            let bullet_end = bullet_start + "• ".len();
            let bullet_range = bullet_start..bullet_end;
            if !overlaps_any(&bullet_range, pills) {
                spans.push(Span::new(bullet_range.start, bullet_range.end).color(p.muted));
            }
            if after.starts_with("[ ] ") || after.starts_with("[x] ") || after.starts_with("[X] ") {
                let task_range = bullet_end..(bullet_end + 3);
                if !overlaps_any(&task_range, pills) {
                    let checked = !after.starts_with("[ ] ");
                    let tint = if checked { p.accent } else { p.muted };
                    spans.push(Span::new(task_range.start, task_range.end).mono().color(tint));
                }
            }
        }
    });
}

fn prompt_decorations(
    src: &str,
    pills: &[Range<usize>],
    selection: Option<&Range<usize>>,
    p: &Pal,
) -> (Vec<Span>, Vec<StrikeSpan>) {
    let mut spans = Vec::new();
    let mut strikes = Vec::new();

    decorate_unicode_bullets(&mut spans, src, pills, p);

    for (event, range) in crate::media::parse::markdown_parser(src).into_offset_iter() {
        if range.start >= range.end || range.end > src.len() || overlaps_any(&range, pills) {
            continue;
        }
        let span = Span::new(range.start, range.end);
        match event {
            Event::Start(Tag::Heading { .. }) => {
                spans.push(span.bold());
                decorate_heading_marker(&mut spans, src, &range, p.faint);
            }
            Event::Start(Tag::Strong) => {
                spans.push(span.bold());
                let delim = src.as_bytes()[range.start];
                if delim == b'*' || delim == b'_' {
                    dim_symmetric_delimiters(&mut spans, src, &range, delim, p.faint);
                }
            }
            Event::Start(Tag::Emphasis) => {
                spans.push(span.italic());
                let delim = src.as_bytes()[range.start];
                if delim == b'*' || delim == b'_' {
                    dim_symmetric_delimiters(&mut spans, src, &range, delim, p.faint);
                }
            }
            Event::Start(Tag::Strikethrough) => {
                strikes.push((range.start, range.end, Some(p.muted)));
                spans.push(span.color(p.muted));
                dim_symmetric_delimiters(&mut spans, src, &range, b'~', p.faint);
            }
            Event::Start(Tag::Link { .. } | Tag::Image { .. }) => {
                decorate_link_or_image(&mut spans, src, &range, p);
            }
            Event::Code(_) => {
                decorate_inline_code(&mut spans, src, &range, selection, p);
            }
            Event::Start(Tag::CodeBlock(_)) => {
                spans.push(span.mono().bg(p.inline_code_bg, 3.0));
            }
            Event::Start(Tag::BlockQuote(_)) => {
                spans.push(span.color(p.muted).italic());
                decorate_blockquote_markers(&mut spans, src, &range, p.faint);
            }
            Event::Start(Tag::Item) => {
                decorate_list_item_marker(&mut spans, src, &range, p.faint);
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

    (spans, strikes)
}

