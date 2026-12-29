//! Full-screen side-panel expansion controls and unified Chat + Panel top tab bar (`SideExpand`).

use opencode_ui::focus::FocusExt;
use opencode_ui::palette::Pal;
use opencode_ui::virtual_key::with_prefixed_key;
use rune::{Color, El, Icon, Tx, el, icon, row, text};
use rune_theme_opencode::icons as ic;

use crate::SessionPane;
use crate::host::PanelsHost;
use crate::state::{
    SideMenu, close_side_tab, open_side_new_tab, press_side_toggle, resolve_side_region,
    select_expanded_panel_tab, side_open, toggle_side_expand,
};

use super::widths::{
    CLOSE_BTN, CLOSE_END, CLOSE_ICON, CLOSE_INSET, TAB_GAP, TAB_H, TAB_PAD_X, TAB_UI, tab_natural,
};
use super::{add_tab_button_face, pane_keys, safe_id, side_toggle_slot_face, strip_icon_btn};

static EXPAND_ICON: Icon = Icon {
    name: "panel-expand",
    view: 16.0,
    body: r#"<path d="M10 2.5H13.5V6M6 13.5H2.5V10M13.5 2.5L9.25 6.75M2.5 13.5L6.75 9.25" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

static RESTORE_SPLIT_ICON: Icon = Icon {
    name: "panel-restore-split",
    view: 16.0,
    body: r#"<path d="M2.5 3.5C2.5 2.95 2.95 2.5 3.5 2.5H12.5C13.05 2.5 13.5 2.95 13.5 3.5V12.5C13.5 13.05 13.05 13.5 12.5 13.5H3.5C2.95 13.5 2.5 13.05 2.5 12.5V3.5ZM8 2.5V13.5" stroke="currentColor" stroke-width="1.25" fill="none"/>"#,
};

static CHAT_TAB_ICON: Icon = Icon {
    name: "panel-chat-tab",
    view: 16.0,
    body: r#"<path d="M2.75 3.5C2.75 2.95 3.2 2.5 3.75 2.5H12.25C12.8 2.5 13.25 2.95 13.25 3.5V10.25C13.25 10.8 12.8 11.25 12.25 11.25H6.25L3.25 13.5V11.25H3.75C3.2 11.25 2.75 10.8 2.75 10.25V3.5Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round" fill="none"/>"#,
};

#[inline(never)]
pub(super) fn expand_panel_button_face(p: &Pal, expanded: bool) -> El {
    let label = if expanded { opencode_i18n::t!("rune.panel.expand.restore") } else { opencode_i18n::t!("rune.panel.expand") };
    strip_icon_btn(p, "side-expand-toggle", label, 28.0, 6.0)
        .help(label)
        .child(icon(if expanded { &RESTORE_SPLIT_ICON } else { &EXPAND_ICON }, 15.0).color(p.icon_muted))
}

#[inline(never)]
pub(super) fn chat_peer_tab_face(p: &Pal, active: bool) -> El {
    row()
        .key("side-peer-chat-tab")
        .role("tab")
        .focusable(true)
        .focus_selected(active)
        .a11y_selected(active)
        .focus_inset(p)
        .h(TAB_H)
        .px(TAB_PAD_X)
        .gap(TAB_GAP)
        .center_y()
        .radius(6.0)
        .fill(if active { p.layer2 } else { Color::TRANSPARENT })
        .hover(if active { p.layer2 } else { p.hover })
        .press(p.pressed)
        .child(icon(&CHAT_TAB_ICON, 14.0).color(if active { p.icon } else { p.icon_muted }))
        .child(text(opencode_i18n::t!("rune.panel.expand.chat")).font(TAB_UI).color(if active { p.text } else { p.muted }))
}

trait ExpandedChatOps {
    fn wire_select_tab(&self, tab: El, key: String) -> El;
    fn wire_close_tab(&self, btn: El, key: String) -> El;
    fn wire_add(&self, btn: El) -> El;
    fn wire_restore(&self, btn: El) -> El;
    fn wire_toggle(&self, btn: El) -> El;
}

impl<H: PanelsHost + 'static> ExpandedChatOps for H {
    fn wire_select_tab(&self, tab: El, key: String) -> El {
        tab.on_press(move |s: &mut H, tx: &mut Tx| select_expanded_panel_tab(s, &key, tx))
    }
    fn wire_close_tab(&self, btn: El, key: String) -> El {
        btn.on_press(move |s: &mut H, tx: &mut Tx| close_side_tab(s, &key, tx))
    }
    fn wire_add(&self, btn: El) -> El {
        btn.on_press(|s: &mut H, tx: &mut Tx| {
            s.side_mut().expand.step(crate::state::SideExpandEvent::SelectPanelTab);
            open_side_new_tab(s, SessionPane::Side);
            tx.instant();
        })
    }
    fn wire_restore(&self, btn: El) -> El {
        btn.on_press(|s: &mut H, tx: &mut Tx| toggle_side_expand(s, tx))
    }
    fn wire_toggle(&self, btn: El) -> El {
        btn.on_press(|s: &mut H, tx: &mut Tx| press_side_toggle(s, tx))
    }
}

/// Unified top tab bar rendered above Chat when the side panel is in `SideExpand::ExpandedChat`
/// mode so Chat and all open side-panel tabs stay peers in one continuous top strip with zero
/// layout shift against `tab_bar`.
#[inline]
pub fn expanded_chat_bar<H: PanelsHost + 'static>(host: &H, p: &Pal) -> Option<El> {
    expanded_chat_bar_inner(host, host, p)
}

#[inline(never)]
fn expanded_chat_bar_inner(
    host: &dyn PanelsHost,
    ops: &dyn ExpandedChatOps,
    p: &Pal,
) -> Option<El> {
    if !side_open(host) || !host.side().expand.shows_full_chat() {
        return None;
    }
    let reg = resolve_side_region(host)?;
    let keys = pane_keys(SessionPane::Side);
    let mut strip = row()
        .key("expanded-chat-tabs")
        .gap(8.0)
        .center_y()
        .grow(1.0)
        .min_w(0.0);
    let lead_w = host.expanded_leading_inset();
    if lead_w > 0.0 {
        strip = strip.child(el().key("expanded-leading-slot").w(lead_w).h(28.0));
    }
    strip = strip.child(chat_peer_tab_face(p, true));

    for entry in reg.strip.iter().filter(|e| e.pane == SessionPane::Side && !e.tab.hidden) {
        let safe = safe_id(&entry.key);
        let closable = entry.tab.closable != crate::CloseButtonMode::None;
        let lead = entry.provider.lead(host, p, &entry.tab, false);
        let width = tab_natural(entry, lead.is_some()) + host.panel_tab_extra_w(entry.plugin, &entry.tab);
        let mut pill = with_prefixed_key("expanded-peer-", &safe, |k| row().key(k))
            .role("tab")
            .focusable(true)
            .focus_inset(p)
            .w(width)
            .h(TAB_H)
            .pl(TAB_PAD_X)
            .pr(if closable { CLOSE_END } else { TAB_PAD_X })
            .gap(TAB_GAP)
            .center_y()
            .radius(6.0);
        if let Some(label) = lead {
            pill = pill.child(
                row()
                    .key("lead")
                    .h_full()
                    .center_y()
                    .shrink()
                    .min_w(0.0)
                    .clip_x()
                    .child(label.shrink().min_w(0.0)),
            );
        } else {
            if let Some(glyph) = &entry.tab.icon {
                pill = pill.child(icon(glyph, 14.0).color(p.icon_muted));
            }
            pill = pill.child(text(entry.tab.title.clone()).font(TAB_UI).color(p.muted));
        }
        let pill = ops.wire_select_tab(pill, entry.key.clone());

        let close = closable.then(|| {
            let btn = with_prefixed_key("expanded-peer-close-", &safe, |k| el().key(k))
                .role("button")
                .label_static(opencode_i18n::t!("common.closeTab"))
                .size(CLOSE_BTN, CLOSE_BTN)
                .radius(4.0)
                .center()
                .hover(p.hover)
                .press(p.pressed)
                .child(icon(&ic::CLOSE, CLOSE_ICON).color(p.icon_muted))
                .pin(None, Some(CLOSE_INSET), Some(CLOSE_INSET), None);
            ops.wire_close_tab(btn, entry.key.clone())
        });

        let slot = with_prefixed_key("expanded-peer-slot-", &safe, |k| row().key(k))
            .role("none")
            .w(width)
            .h(TAB_H)
            .radius(6.0)
            .fill(Color::TRANSPARENT)
            .hover(p.hover)
            .hover_group_focus()
            .child(pill)
            .children(close);
        strip = strip.child(slot);
    }

    let menu_open = matches!(host.side().menu, SideMenu::Add { pane: SessionPane::Side, .. });
    strip = strip.child(ops.wire_add(add_tab_button_face(p, keys, menu_open)));

    let restore = ops.wire_restore(expand_panel_button_face(p, true));
    let toggle_slot = ops.wire_toggle(side_toggle_slot_face(true, host.layout_tray()));
    let controls = row().gap(8.0).center_y().no_window_drag().child(restore).child(toggle_slot);
    let pad_x = opencode_ui::style::HEADER_INSET;
    let bar = row()
        .key("expanded-chat-header")
        .w_full()
        .h(opencode_ui::style::HEADER_H)
        .pl(pad_x)
        .pr(pad_x)
        .gap(8.0)
        .center_y()
        .border_sides([0.0, 0.0, 0.5, 0.0], p.border_muted)
        .child(strip)
        .child(controls);
    Some(if host.panel_header_window_drag() { bar.window_drag_thresholded() } else { bar })
}
