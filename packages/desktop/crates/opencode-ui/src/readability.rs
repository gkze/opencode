//! High-readability timeline mode and Markdown table look: per-frame typography and layout state.
//!
//! Keeps the user's active theme and color scheme untouched; only typography (size, leading,
//! weight, tabular/disambiguated numerals, inline-code sizing, table cell leading) and prose
//! measure (`560 pt`) adapt when enabled.

use std::cell::Cell;

/// Visual treatment for Markdown tables in replies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum TableLook {
    /// No-outer-stroke Console tray: 3 pt `layer_01` bezel with fill-defined outer edge,
    /// concentric inner `bg_base` body card (one crisp 0.5 pt inner ring), `Optimal` column sizing,
    /// narrow-table hugging, right-aligned numeric columns, NBSP units, and `24 pt` edge fade.
    #[default]
    ConsoleV2 = 0,
    /// Official Electron Console data-table preset (`table_card`: 2 pt tray + both strokes).
    LegacyTray = 1,
    /// Single flat `bg_base` card with 3 % header tint (PR #2567).
    Flat = 2,
    /// Concentric `6 -> 3 pt` tonal tray and body card with zero outer or inner strokes.
    TonalTray = 3,
    /// Floating horizontal rules with no outer card box and no header tint.
    Hairline = 4,
}

impl TableLook {
    /// Parses a `--table-look` flag value (`v2` / `legacy` / `flat` / `tonal` / `hairline`).
    pub fn parse(raw: &str) -> Self {
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("legacy")
            || trimmed.eq_ignore_ascii_case("old")
            || trimmed.eq_ignore_ascii_case("tray")
        {
            Self::LegacyTray
        } else if trimmed.eq_ignore_ascii_case("flat") || trimmed == "2567" {
            Self::Flat
        } else if trimmed.eq_ignore_ascii_case("tonal") {
            Self::TonalTray
        } else if trimmed.eq_ignore_ascii_case("hairline") {
            Self::Hairline
        } else {
            Self::ConsoleV2
        }
    }

    /// Whether [`session_view::table_fmt`] enhances GFM tables (NBSP units/short headers and
    /// numeric right-alignment) for this surface.
    pub fn enhances_markdown(self) -> bool {
        matches!(self, Self::ConsoleV2 | Self::TonalTray | Self::Hairline)
    }
}

/// Horizontal width mode for top-level Markdown tables in replies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum TableWidth {
    Column = 0,
    BleedRight = 1,
    #[default]
    BleedSymmetric = 2,
    /// Start-anchored three-regime breakout: stay flush with the prose start edge inside the
    /// column, expand into the trailing gutter first, and center only when the table must cross
    /// the start spine.
    Auto = 3,
}

/// Horizontal scroll edge-fade width for wide Markdown tables.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum TableFade {
    Pt16 = 0,
    #[default]
    Pt24 = 1,
    Pt36 = 2,
    Pt56 = 3,
}

impl TableFade {
    pub fn points(self) -> f32 {
        match self {
            Self::Pt16 => 16.0,
            Self::Pt24 => 24.0,
            Self::Pt36 => 36.0,
            Self::Pt56 => 56.0,
        }
    }
}

/// How the columns of a Markdown table that outgrows its width share what room is left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum TableColumns {
    /// Share the shortfall in proportion to each column's natural width, as
    /// `table-layout: auto` does: long prose keeps most of its line and a medium header wraps a
    /// little instead of leaving a tall empty column.
    Proportional = 0,
    /// Water-fill from the widest column down until the table fits, keeping short headers flat.
    WidestFirst = 1,
    /// Content-aware discrete breakpoint solver: keeps atomic numbers/IDs flat, wraps and
    /// bottom-aligns long headers when squeezed, adds optical seam padding, compacts dense wide
    /// tables before scrolling, and pins the first column when scrolling.
    #[default]
    Optimal = 2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LookSource {
    Knobs(TableLook),
    Pinned(TableLook),
}

impl LookSource {
    fn look(self) -> TableLook {
        match self {
            Self::Knobs(look) | Self::Pinned(look) => look,
        }
    }
}

/// Leading in tenths, encoded in bits 12..16 of `stamp()` as `offset + 1` (0 preserves native metrics).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineHeight(u8);

impl LineHeight {
    const MIN: u8 = 12;
    const MAX: u8 = 24;

    pub fn choices() -> impl Iterator<Item = Self> {
        (Self::MIN..=Self::MAX).map(Self)
    }

    pub fn from_ratio(ratio: f64) -> Option<Self> {
        if !ratio.is_finite() {
            return None;
        }
        Some(Self(((ratio * 10.0).round() as u8).clamp(Self::MIN, Self::MAX)))
    }

    pub fn ratio(self) -> f64 {
        f64::from(self.0) / 10.0
    }
}

const _: () = assert!(LineHeight::MAX - LineHeight::MIN < 15);

/// Canonical prose and monospace font-size bounds in px (`settings.v3` -> `appearance.fontSize`).
pub const FONT_SIZE_DEFAULT: u16 = 14;
pub const FONT_SIZE_MIN: u16 = 10;
pub const FONT_SIZE_MAX: u16 = 24;
const MONO_BASE_PX: f32 = 13.0;

const _: () = assert!(FONT_SIZE_MAX - FONT_SIZE_MIN < 15);

/// Clamps a finite font size in px to `FONT_SIZE_MIN..=FONT_SIZE_MAX`.
pub fn clamp_font_size(px: f64) -> u16 {
    if !px.is_finite() {
        return FONT_SIZE_DEFAULT;
    }
    px.round().clamp(f64::from(FONT_SIZE_MIN), f64::from(FONT_SIZE_MAX)) as u16
}

thread_local! {
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    /// Whether the active text renderer dilates light stems (e.g. `FontSmoothing::On` / `Windfoil`).
    static DILATED: Cell<bool> = const { Cell::new(false) };
    static DEFAULT_LOOK: Cell<LookSource> = const { Cell::new(LookSource::Knobs(TableLook::ConsoleV2)) };
    static LOOK: Cell<LookSource> = const { Cell::new(LookSource::Knobs(TableLook::ConsoleV2)) };
    static TABLE_WIDTH: Cell<TableWidth> = const { Cell::new(TableWidth::BleedSymmetric) };
    static TABLE_HUG: Cell<bool> = const { Cell::new(true) };
    static TABLE_FADE: Cell<TableFade> = const { Cell::new(TableFade::Pt24) };
    static TABLE_COLUMNS: Cell<TableColumns> = const { Cell::new(TableColumns::Optimal) };
    static USER_MARKDOWN: Cell<bool> = const { Cell::new(true) };
    static LINE_HEIGHT: Cell<Option<LineHeight>> = const { Cell::new(None) };
    static FONT_SIZE: Cell<u16> = const { Cell::new(FONT_SIZE_DEFAULT) };
    static MONO_FONT_SIZE: Cell<Option<u16>> = const { Cell::new(None) };
}

pub fn set_line_height(value: Option<LineHeight>) {
    LINE_HEIGHT.set(value);
}

pub fn set_font_size(px: u16) {
    FONT_SIZE.set(px.clamp(FONT_SIZE_MIN, FONT_SIZE_MAX));
}

pub fn set_mono_font_size(px: Option<u16>) {
    MONO_FONT_SIZE.set(px.map(|n| n.clamp(FONT_SIZE_MIN, FONT_SIZE_MAX)));
}

pub fn mono_font_size() -> Option<u16> {
    MONO_FONT_SIZE.get()
}

pub fn prose_scale() -> f32 {
    let px = FONT_SIZE.get();
    if px == FONT_SIZE_DEFAULT { 1.0 } else { f32::from(px) / f32::from(FONT_SIZE_DEFAULT) }
}

pub fn leading(font: rune::TextStyle) -> rune::TextStyle {
    LINE_HEIGHT.get().map_or(font, |height| font.lh(font.size * height.ratio() as f32))
}

/// Factor that keeps a line-height floor measured at the default type settings below what the
/// user's settings paint: 1 at the defaults, otherwise the smallest size and leading on offer.
pub fn line_floor_scale() -> f32 {
    let native = FONT_SIZE.get() == FONT_SIZE_DEFAULT && MONO_FONT_SIZE.get().is_none() && LINE_HEIGHT.get().is_none();
    if native { 1.0 } else { 0.63 }
}

fn scale_style(font: rune::TextStyle, scale: f32) -> rune::TextStyle {
    if scale == 1.0 {
        return font;
    }
    let scaled_lh = font.line_px() * scale;
    rune::TextStyle { size: font.size * scale, ..font }.lh(scaled_lh)
}

/// Scales a prose text style (body, headings, tables) by the user's Font size setting.
pub fn scale_prose(font: rune::TextStyle) -> rune::TextStyle {
    scale_style(font, prose_scale())
}

/// Scales a prose text style by Font size and applies the user's Line height when set.
pub fn prose(font: rune::TextStyle) -> rune::TextStyle {
    leading(scale_prose(font))
}

/// Scales a monospace text style (13 px baseline) by the user's Monospace font size when set.
pub fn scale_mono(font: rune::TextStyle) -> rune::TextStyle {
    let Some(px) = MONO_FONT_SIZE.get() else {
        return font;
    };
    scale_style(font, f32::from(px) / MONO_BASE_PX)
}

/// Scales a monospace row height (13 px baseline) by the user's Monospace font size when set.
pub fn scale_mono_lh(base_lh: f32) -> f32 {
    let Some(px) = MONO_FONT_SIZE.get() else {
        return base_lh;
    };
    (base_lh * f32::from(px) / MONO_BASE_PX).round().max(f32::from(px) + 2.0)
}

/// Pushes this frame's readability state before `pal()` and view building.
pub fn set_frame(active: bool, dilated: bool) {
    ACTIVE.set(active);
    DILATED.set(dilated);
}

/// Pushes this frame's live ⌥⇧⌘K `Tables` knob values before view and row building.
pub fn sync_table_knobs(
    look: TableLook,
    width: TableWidth,
    hug: bool,
    fade: TableFade,
    columns: TableColumns,
) {
    if matches!(LOOK.get(), LookSource::Knobs(_)) {
        LOOK.set(LookSource::Knobs(look));
    }
    TABLE_WIDTH.set(width);
    TABLE_HUG.set(hug);
    TABLE_FADE.set(fade);
    TABLE_COLUMNS.set(columns);
}

/// Sets the launch baseline Markdown table look (from `--table-look`) and pins it active.
pub fn set_default_table_look(look: TableLook) {
    DEFAULT_LOOK.set(LookSource::Pinned(look));
    LOOK.set(LookSource::Pinned(look));
}

/// Temporarily overrides the active Markdown table look (for `Prototypes/Tables`).
pub fn set_table_look(look: TableLook) {
    LOOK.set(LookSource::Pinned(look));
}

/// Restores the launch baseline Markdown table look when switching scenes or stories.
pub fn reset_table_look() {
    LOOK.set(DEFAULT_LOOK.get());
}

/// The active Markdown table look.
pub fn table_look() -> TableLook {
    LOOK.get().look()
}

/// The active horizontal width mode for top-level Markdown tables.
pub fn table_width() -> TableWidth {
    TABLE_WIDTH.get()
}

/// Whether narrow Markdown tables hug their columns instead of stretching full width.
pub fn table_hug() -> bool {
    TABLE_HUG.get()
}

/// The active horizontal scroll edge-fade width for wide Markdown tables.
pub fn table_fade() -> TableFade {
    TABLE_FADE.get()
}

/// How the columns of a squeezed Markdown table share its width.
pub fn table_columns() -> TableColumns {
    TABLE_COLUMNS.get()
}

/// Whether the High-readability timeline mode is active on this frame.
pub fn active() -> bool {
    ACTIVE.get()
}

/// Whether the renderer applies stem dilation (`FontSmoothing::On` / `Windfoil`).
pub fn dilated() -> bool {
    DILATED.get()
}

/// Pushes this frame's `User message Markdown` ⌘⇧K knob state before view and row building.
pub fn set_user_markdown(on: bool) {
    USER_MARKDOWN.set(on);
}

/// Whether user message bubbles render Markdown syntax on this frame.
pub fn user_markdown() -> bool {
    USER_MARKDOWN.get()
}

/// Compact stamp for memoization tuples (`timeline/mod.rs`, `session.rs`, `composer.rs`).
pub fn stamp() -> u32 {
    u32::from(ACTIVE.get())
        | (u32::from(DILATED.get()) << 1)
        | ((table_look() as u32) << 2)
        | ((TABLE_WIDTH.get() as u32) << 5)
        | (u32::from(TABLE_HUG.get()) << 7)
        | ((TABLE_FADE.get() as u32) << 8)
        | (u32::from(USER_MARKDOWN.get()) << 10)
        | ((TABLE_COLUMNS.get() as u32) << 11)
        | (LINE_HEIGHT.get().map_or(0, |h| u32::from(h.0 - LineHeight::MIN + 1)) << 12)
        | (u32::from(FONT_SIZE.get() - FONT_SIZE_MIN) << 16)
        | (MONO_FONT_SIZE.get().map_or(0, |px| u32::from(px - FONT_SIZE_MIN + 1)) << 20)
}
