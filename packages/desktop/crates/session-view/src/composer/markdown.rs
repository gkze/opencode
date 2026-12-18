//! Live Markdown source styling, list editing, and full `rune_kit::Markdown` preview for the Rune composer.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashSet;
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
    static PREVIEW_SURFACES: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
    static STYLE_CACHE: RefCell<Option<Cached>> = const { RefCell::new(None) };
}

fn color_key(c: Color) -> [u32; 4] {
    [c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()]
}

/// Whether the composer identified by `surface` is currently showing a rendered Markdown preview.
pub(crate) fn preview_active(surface: u64) -> bool {
    PREVIEW_SURFACES.with(|set| set.borrow().contains(&surface))
}

/// Toggles rendered Markdown preview for `surface` and returns the new active state.
pub(crate) fn toggle_preview(surface: u64) -> bool {
    PREVIEW_SURFACES.with(|set| {
        let mut set = set.borrow_mut();
        if set.remove(&surface) {
            false
        } else {
            set.insert(surface);
            true
        }
    })
}

/// Clears rendered Markdown preview for `surface`.
pub(crate) fn clear_preview(surface: u64) {
    PREVIEW_SURFACES.with(|set| {
        set.borrow_mut().remove(&surface);
    });
}

/// Normalizes line-leading `• ` bullets back to standard `- ` Markdown lists (outside fenced code
/// blocks) so both `rune_kit::Markdown` preview and sent prompts produce standard GFM lists.
pub(crate) fn normalize_bullet_markdown(src: &str) -> Cow<'_, str> {
    if !src.contains('•') {
        return Cow::Borrowed(src);
    }
    let mut out = String::with_capacity(src.len());
    let mut in_fence = false;
    for (idx, line) in src.split('\n').enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            out.push_str(line);
            continue;
        }
        if !in_fence {
            let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
            if let Some(rest) = line[indent..].strip_prefix("• ") {
                out.push_str(&line[..indent]);
                out.push_str("- ");
                out.push_str(rest);
                continue;
            }
        }
        out.push_str(line);
    }
    Cow::Owned(out)
}

/// Replaces line-leading `• ` bullets with `- ` in-place on `edit` right before sending.
pub fn normalize_edit_bullets(edit: &mut TextEdit) {
    if !edit.text.contains('•') {
        return;
    }
    let mut ranges = Vec::new();
    let mut offset = 0usize;
    let mut in_fence = false;
    for line in edit.text.split('\n') {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        } else if !in_fence {
            let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
            if line[indent..].starts_with("• ") {
                let start = offset + indent;
                ranges.push(start..(start + '•'.len_utf8()));
            }
        }
        offset += line.len() + 1;
    }
    for range in ranges.into_iter().rev() {
        edit.set_selection(range.start, range.end);
        edit.insert("-");
    }
    let end = edit.text.len();
    edit.set_selection(end, end);
}

fn inside_code_fence(text: &str, before: usize) -> bool {
    let mut in_fence = false;
    for line in text[..before].split('\n') {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        }
    }
    in_fence
}

/// Converts `- ` or `* ` typed at the start of a line into a live `• ` bullet.
pub(crate) fn apply_list_shortcut(edit: &mut TextEdit) -> bool {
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
    if marker != "- " && marker != "* " {
        return false;
    }
    let pos = line_start + indent;
    edit.set_selection(pos, pos + 1);
    edit.insert("•");
    let after = pos + '•'.len_utf8() + 1;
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

/// Handles Shift+Return (continue or exit list) and Backspace (remove bullet marker at item start).
pub(crate) fn handle_list_key(edit: &mut TextEdit, ev: &KeyEvent) -> bool {
    if edit.is_composing() {
        return false;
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
pub(crate) fn preview_button<S: ComposerHost>(p: &Pal, surface: u64, active: bool) -> El {
    let label = if active { "Edit Markdown" } else { "Preview Markdown" };
    let glyph = if active { &ic::EDIT } else { &ic::OUTLINE_EYE };
    let tint = if active { p.accent } else { p.icon_muted };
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
            let now_active = toggle_preview(surface);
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
    surface: u64,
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
            clear_preview(surface);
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
    let mut offset = 0usize;
    let mut in_fence = false;
    for line in src.split('\n') {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        } else if !in_fence {
            let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
            if let Some(after) = line[indent..].strip_prefix("• ") {
                let bullet_start = offset + indent;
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
        }
        offset += line.len() + 1;
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn test_pal() -> std::sync::Arc<Pal> {
        crate::palette::pal(true)
    }

    #[test]
    fn decorates_headings_quotes_tasks_rules_links_code_and_emphasis() {
        let p = test_pal();
        let src = "# Title\n\n> quoted\n\n- [ ] todo\n- [x] done with **bold** and *em* and ~~strike~~\n\nSee [docs](https://opencode.ai) and `code`\n\n---";
        let (spans, strikes) = prompt_decorations(src, &[], None, &p);

        assert!(!spans.is_empty());
        assert_eq!(strikes.len(), 1);
        let strike_start = src.find("~~strike~~").expect("strike token present");
        assert_eq!(strikes[0].0, strike_start);
        assert_eq!(strikes[0].1, strike_start + "~~strike~~".len());
    }

    #[test]
    fn skips_spans_overlapping_mention_pills() {
        let p = test_pal();
        let src = "Check @src/_file_.ts and *bold*";
        let pill_start = src.find("@src/_file_.ts").expect("mention pill present");
        let pill = pill_start..(pill_start + "@src/_file_.ts".len());
        let (spans, _) = prompt_decorations(src, std::slice::from_ref(&pill), None, &p);

        for span in &spans {
            let start = span.start as usize;
            let end = span.end as usize;
            assert!(
                end <= pill.start || start >= pill.end,
                "span {:?} overlapped pill {:?}",
                start..end,
                pill
            );
        }
        assert!(!spans.is_empty());
    }

    #[test]
    fn dims_bullet_and_ordered_list_markers() {
        let p = test_pal();
        let src = "- Hmm\n1. First";
        let (spans, _) = prompt_decorations(src, &[], None, &p);
        let ranges: Vec<(usize, usize)> = spans.iter().map(|s| (s.start as usize, s.end as usize)).collect();
        assert!(ranges.contains(&(0, 2)), "expected dimmed '- ' marker in {ranges:?}");
        let ord_start = src.find("1. ").expect("ordered marker present");
        assert!(
            ranges.contains(&(ord_start, ord_start + 3)),
            "expected dimmed '1. ' marker in {ranges:?}"
        );
    }

    #[test]
    fn conceals_inline_code_backticks_outside_selection_and_reveals_when_editing() {
        let p = test_pal();
        let src = "say `it` now";
        let open = src.find('`').expect("open backtick");
        let close = src.rfind('`').expect("close backtick");

        let (hidden_spans, _) = prompt_decorations(src, &[], Some(&(src.len()..src.len())), &p);
        assert!(hidden_spans.iter().any(|s| {
            s.start as usize == open && s.end as usize == open + 1 && s.size == Some(HIDDEN_SIZE)
        }));
        assert!(hidden_spans.iter().any(|s| {
            s.start as usize == close && s.end as usize == close + 1 && s.size == Some(HIDDEN_SIZE)
        }));

        let (just_closed, _) = prompt_decorations(src, &[], Some(&(close + 1..close + 1)), &p);
        assert!(just_closed.iter().any(|s| {
            s.start as usize == open && s.end as usize == open + 1 && s.size == Some(HIDDEN_SIZE)
        }));
        assert!(just_closed.iter().any(|s| {
            s.start as usize == close && s.end as usize == close + 1 && s.size == Some(HIDDEN_SIZE)
        }));

        let (editing_spans, _) = prompt_decorations(src, &[], Some(&(open + 2..open + 2)), &p);
        assert!(!editing_spans.iter().any(|s| s.size == Some(HIDDEN_SIZE)));
    }

    #[test]
    fn converts_dash_space_to_live_bullet_and_continues_or_exits_on_shift_return_and_backspace() {
        let mut edit = TextEdit::new("- ");
        edit.set_selection(2, 2);
        assert!(apply_list_shortcut(&mut edit));
        assert_eq!(edit.text, "• ");

        edit.insert("first");
        let shift_enter = KeyEvent {
            key: Key::Enter,
            mods: rune::Mods { shift: true, ..rune::Mods::default() },
        };
        assert!(handle_list_key(&mut edit, &shift_enter));
        assert_eq!(edit.text, "• first\n• ");

        assert!(handle_list_key(&mut edit, &shift_enter));
        assert_eq!(edit.text, "• first\n");

        edit.insert("1. one");
        assert!(handle_list_key(&mut edit, &shift_enter));
        assert_eq!(edit.text, "• first\n1. one\n2. ");
        let backspace = KeyEvent { key: Key::Backspace, mods: rune::Mods::default() };
        assert!(handle_list_key(&mut edit, &backspace));
        assert_eq!(edit.text, "• first\n1. one\n");

        normalize_edit_bullets(&mut edit);
        assert_eq!(edit.text, "- first\n1. one\n");
    }

    #[test]
    fn preview_toggle_tracks_surface_lifecycle() {
        let surface = 0xDEAD_BEEF_u64;
        clear_preview(surface);
        assert!(!preview_active(surface));
        assert!(toggle_preview(surface));
        assert!(preview_active(surface));
        assert!(!toggle_preview(surface));
        assert!(!preview_active(surface));
    }
}
