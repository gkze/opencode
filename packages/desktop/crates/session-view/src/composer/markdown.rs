//! Inline Markdown source styling for the session composer without rewriting buffer offsets.

use std::cell::RefCell;
use std::hash::{DefaultHasher, Hash, Hasher};

use rune::{Color, El, Span};
use rune_markdown::{Event, Tag};

use crate::palette::Pal;

const MAX_MARKDOWN_BYTES: usize = 65_536;

type Key = (u64, usize, [u32; 4], [u32; 4], [u32; 4], [u32; 4]);
type Cached = (Key, Vec<Span>, Vec<(usize, usize, Option<Color>)>);

fn color_key(c: Color) -> [u32; 4] {
    [c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()]
}

/// Style source ranges without rewriting the editor buffer or its selection offsets.
pub(super) fn decorate_prompt(field: El, src: &str, p: &Pal) -> El {
    if src.len() > MAX_MARKDOWN_BYTES {
        return field;
    }
    let mut h = DefaultHasher::new();
    src.hash(&mut h);
    let key: Key = (
        h.finish(),
        src.len(),
        color_key(p.muted),
        color_key(p.faint),
        color_key(p.accent),
        color_key(p.inline_code_bg),
    );
    thread_local! {
        static CACHE: RefCell<Option<Cached>> = const { RefCell::new(None) };
    }
    let (spans, strikes) = CACHE.with_borrow_mut(|slot| {
        if let Some((k, sp, st)) = slot.as_ref() && *k == key {
            return (sp.clone(), st.clone());
        }
        let mut spans = Vec::new();
        let mut strikes = Vec::new();
        for (event, range) in crate::media::parse::markdown_parser(src).into_offset_iter() {
            let span = Span::new(range.start, range.end);
            spans.push(match event {
                Event::Start(Tag::Strong | Tag::Heading { .. }) => span.bold(),
                Event::Start(Tag::Emphasis) => span.italic(),
                Event::Start(Tag::Strikethrough) => {
                    strikes.push((range.start, range.end, Some(p.muted)));
                    span.color(p.muted)
                }
                Event::Start(Tag::Link { .. }) => span.color(p.accent).underline(p.accent),
                Event::Code(_) => {
                    let slice = &src[range.start..range.end];
                    let fence = slice.bytes().take_while(|&b| b == b'`').count();
                    let open_end = range.start + fence;
                    let close_start = range.end.saturating_sub(fence);
                    if fence > 0 && open_end < close_start && slice.ends_with(&slice[..fence]) {
                        spans.push(Span::new(range.start, open_end).mono().color(p.faint));
                        spans.push(Span::new(open_end, close_start).mono().bg(p.inline_code_bg, 3.0));
                        spans.push(Span::new(close_start, range.end).mono().color(p.faint));
                    } else {
                        spans.push(span.mono().bg(p.inline_code_bg, 3.0));
                    }
                    continue;
                }
                Event::Start(Tag::CodeBlock(_)) => span.mono().bg(p.inline_code_bg, 3.0),
                _ => continue,
            });
        }
        *slot = Some((key, spans.clone(), strikes.clone()));
        (spans, strikes)
    });
    field.spans(spans).strikes(strikes)
}