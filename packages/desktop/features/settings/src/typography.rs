//! The Appearance settings that size code and space prose; unset, each keeps the native metrics.

use opencode_ui::readability::{FONT_SIZE_MAX, FONT_SIZE_MIN, LineHeight, clamp_font_size};
use serde_json::{Map, Value, json};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Typography {
    /// Font size in px for code, diffs, tool output and the terminal (`monoFontSize`, clamped 10..=24).
    pub mono_font_size: Option<u16>,
    /// Line spacing of prose (`lineHeight`, stored as its ratio).
    pub line_height: Option<LineHeight>,
}

impl Typography {
    pub(crate) fn from_json(v: &Value) -> Self {
        Self {
            mono_font_size: v["monoFontSize"].as_f64().filter(|n| n.is_finite()).map(clamp_font_size),
            line_height: v["lineHeight"].as_f64().and_then(LineHeight::from_ratio),
        }
    }

    pub(crate) fn write(self, m: &mut Map<String, Value>) {
        if let Some(px) = self.mono_font_size { m.insert("monoFontSize".into(), json!(px.clamp(FONT_SIZE_MIN, FONT_SIZE_MAX))); }
        if let Some(height) = self.line_height { m.insert("lineHeight".into(), json!(height.ratio())); }
    }
}
