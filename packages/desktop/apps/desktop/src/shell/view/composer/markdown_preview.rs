//! Bounded per-window Markdown preview toggle state stored in `opencode_kernel::StateSlots`.

use std::hash::{DefaultHasher, Hash, Hasher};

use opencode_kernel::Slot;
use rune::Tx;

use super::dock::COMPOSER_EDITOR_REGION;
use crate::{App, Route};

const MAX_MARKDOWN_PREVIEW_KEYS: usize = 32;

#[derive(Default)]
pub(crate) struct ComposerMarkdownPreview {
    active: Vec<u64>,
}

impl ComposerMarkdownPreview {
    fn is_active(&self, key: u64) -> bool {
        self.active.contains(&key)
    }

    fn set(&mut self, key: u64, on: bool) -> bool {
        if on {
            if self.active.contains(&key) {
                return false;
            }
            if self.active.len() >= MAX_MARKDOWN_PREVIEW_KEYS {
                self.active.remove(0);
            }
            self.active.push(key);
            return true;
        }
        let Some(idx) = self.active.iter().position(|&k| k == key) else {
            return false;
        };
        self.active.remove(idx);
        true
    }
}

pub(crate) static COMPOSER_MARKDOWN_PREVIEW: Slot<ComposerMarkdownPreview> = Slot::new();

fn key(s: &App, scope: &str) -> u64 {
    let mut h = DefaultHasher::new();
    match rune::Tracked::untracked(&s.route) {
        Route::Session { server, id } => (1u8, server.as_str(), id.as_str(), scope).hash(&mut h),
        Route::Draft(id) => (2u8, "", id.as_str(), scope).hash(&mut h),
        _ => (0u8, "", "", scope).hash(&mut h),
    }
    h.finish()
}

pub(in crate::shell::view) fn active(s: &App, scope: &str) -> bool {
    s.kernel
        .slots
        .try_untracked(&COMPOSER_MARKDOWN_PREVIEW)
        .is_some_and(|slot| slot.is_active(key(s, scope)))
}

pub(super) fn set(s: &mut App, scope: &str, on: bool, tx: &mut Tx) {
    let k = key(s, scope);
    let changed = s
        .kernel
        .slots
        .try_get_mut(&COMPOSER_MARKDOWN_PREVIEW)
        .is_some_and(|slot| slot.set(k, on));
    if changed && let Some(slot) = s.kernel.slots.try_untracked(&COMPOSER_EDITOR_REGION) {
        let token = match rune::Tracked::untracked(&s.route) {
            Route::Session { .. } => slot.region.mount_token(),
            Route::Draft(_) => slot.draft_region.mount_token(),
            _ => None,
        };
        if let Some(tok) = token {
            tx.invalidate_region(tok);
        }
    }
}
