//! Apply a section's collapse state to its rows.

use std::rc::Rc;

use opencode_kit::model::SharedStr;
use opencode_kit::servers::ServerKey;
use rustc_hash::FxHashMap;

use super::{
    DateSection, FamilyRequest, HiddenMark, NavSession, Row, Section, SectionHeading, SessionEntry, Spec, SpecEntries,
    Status, ViewInput,
};

fn is_cappable(kind: super::SectionKind, heading: Option<&SectionHeading>) -> bool {
    match kind {
        super::SectionKind::Main => true,
        super::SectionKind::Group => !matches!(
            heading,
            Some(SectionHeading::Status(
                super::StatusBucket::NeedsYou | super::StatusBucket::NeedsAttention | super::StatusBucket::Running
            ))
        ),
        _ => false,
    }
}

/// The sessions a section keeps out of sight, and the strongest mark among them.
#[derive(Default)]
struct Hidden {
    sessions: Vec<(ServerKey, SharedStr)>,
    mark: Option<HiddenMark>,
}

impl Hidden {
    fn push(&mut self, session: &NavSession, status: Status, requested: bool) {
        self.sessions.push((session.server.clone(), session.id.clone()));
        if requested {
            self.mark = Some(HiddenMark::Attention);
        } else if matches!(status, Status::Unread | Status::Failed) && self.mark != Some(HiddenMark::Attention) {
            self.mark = Some(HiddenMark::Unread);
        } else if status == Status::Working && self.mark.is_none() {
            self.mark = Some(HiddenMark::Working);
        }
    }
}

pub(super) fn finish(
    item: Spec,
    input: &ViewInput,
    session_limit: Option<usize>,
    requests: &FxHashMap<usize, FamilyRequest>,
    status_of: &dyn Fn(usize, &NavSession) -> Status,
    make_session_row: &dyn Fn(SessionEntry) -> Row,
) -> Section {
    // Today can't collapse: at midnight its sessions would slide into a collapsed Yesterday.
    let collapsible = item.heading.is_some() && !matches!(item.heading, Some(SectionHeading::Date(DateSection::Today)));
    // Hidden starts folded: its id in `collapsed` means it was opened.
    let collapsed = collapsible && input.collapsed.contains(&item.id) != (item.kind == super::SectionKind::Hidden);
    let selected_key = input.selected.as_deref();
    let vhdr_key = format!("nav-vhdr-{}", item.id);
    let vfooter_key = format!("nav-vftr-{}", item.id);
    let cap = if !collapsed && is_cappable(item.kind, item.heading.as_ref()) {
        session_limit
    } else {
        None
    };
    let mut rows = Vec::new();
    let mut hidden = Hidden::default();
    let mut unread: Vec<(ServerKey, SharedStr)> = Vec::new();
    let mut read: Vec<(ServerKey, SharedStr)> = Vec::new();
    let mut running = 0usize;
    let mut capped_remaining = 0usize;
    let mut capped_expanded = false;
    let mut first_overflow_row = None;
    match item.entries {
        SpecEntries::Drafts(drafts) => {
            rows.extend(drafts.into_iter().filter(|d| !collapsed || selected_key == Some(d.draft.key.as_ref())).map(Row::Draft));
        }
        SpecEntries::Sessions(entries) => {
            for e in &entries {
                let s = &input.sessions[e.idx];
                match status_of(e.idx, s) {
                    Status::Unread | Status::Failed => unread.push((s.server.clone(), s.id.clone())),
                    Status::Idle => read.push((s.server.clone(), s.id.clone())),
                    Status::Working => running += 1,
                    Status::Approval | Status::Question => {}
                }
            }
            if collapsed {
                // A collapsed section keeps only the selected row, except the Running tray, which folds
                // away entirely.
                let keep_selected = item.kind != super::SectionKind::Working;
                for mut e in entries {
                    let ses = &input.sessions[e.idx];
                    if keep_selected && selected_key == Some(ses.key.as_ref()) {
                        e.subagents = None;
                        e.more.clear();
                        rows.push(make_session_row(e));
                        continue;
                    }
                    hidden.push(ses, status_of(e.idx, ses), requests.contains_key(&e.idx));
                }
            } else if let Some(base_limit) = cap {
                let extra = input.expanded_limits.get(&item.id).copied().unwrap_or(0);
                let visible_limit = base_limit.saturating_add(extra);
                let mut roots = 0usize;
                // A root and the subagents under it are shown or hidden together.
                for tree in entries.chunk_by(|_, next| next.depth > 0) {
                    roots += 1;
                    let must_show = tree.iter().any(|e| {
                        let ses = &input.sessions[e.idx];
                        selected_key == Some(ses.key.as_ref())
                            || requests.contains_key(&e.idx)
                            || matches!(status_of(e.idx, ses), Status::Working | Status::Approval | Status::Question)
                    });
                    if roots > visible_limit && !must_show {
                        capped_remaining += 1;
                        for e in tree {
                            let ses = &input.sessions[e.idx];
                            hidden.push(ses, status_of(e.idx, ses), requests.contains_key(&e.idx));
                        }
                        continue;
                    }
                    if roots > visible_limit { first_overflow_row.get_or_insert(rows.len()); }
                    rows.extend(tree.iter().cloned().map(make_session_row));
                }
                capped_expanded = extra > 0 && roots > base_limit;
            } else {
                rows.extend(entries.into_iter().map(make_session_row));
            }
        }
    }
    Section {
        id: item.id,
        vhdr_key,
        vfooter_key,
        kind: item.kind,
        heading: item.heading,
        collapsible,
        collapsed,
        rows,
        hidden_mark: hidden.mark,
        hidden_sessions: Rc::from(hidden.sessions),
        unread: Rc::from(unread),
        read: Rc::from(read),
        running,
        capped_remaining,
        capped_expanded,
        first_overflow_row,
    }
}
