//! All management commands are resolved by stable identity on the history writer.
use super::{
    shoots::{frames, make_shoot},
    *,
};

pub enum WorkspaceAction {
    Rename(String, String),
    Split(String, usize),
    Merge(String, String),
    ClearPreviews(String),
    Unlink(String),
}

impl WorkspaceHistory {
    fn position(&self, key: &str) -> Result<usize, WorkspaceError> {
        self.recent
            .iter()
            .position(|r| r.workspace.key() == key)
            .ok_or(WorkspaceError::Conflict)
    }
    pub(super) fn organize(
        &mut self,
        action: WorkspaceAction,
        t: &CancellationToken,
    ) -> Result<(), WorkspaceError> {
        let key = match &action {
            WorkspaceAction::Rename(k, _)
            | WorkspaceAction::Split(k, _)
            | WorkspaceAction::Merge(k, _)
            | WorkspaceAction::ClearPreviews(k)
            | WorkspaceAction::Unlink(k) => k,
        };
        let i = self.position(key)?;
        let saved = self.recent[i].workspace.clone();
        match action {
            WorkspaceAction::Rename(_, name) => {
                let name = name.trim();
                if name.is_empty()
                    || name.chars().count() > 80
                    || name.chars().any(char::is_control)
                {
                    return Err(WorkspaceError::Conflict);
                }
                self.recent[i].title = name.to_owned();
            }
            WorkspaceAction::Unlink(_) => {
                self.recent[i]
                    .workspace
                    .origin
                    .card
                    .as_mut()
                    .ok_or(WorkspaceError::Conflict)?
                    .linked = None;
            }
            WorkspaceAction::Split(_, at) => {
                if !saved.is_shoot() || at == 0 || at >= saved.count {
                    return Err(WorkspaceError::Conflict);
                }
                let all = frames(&saved, t)?;
                let selected: Vec<_> = all.iter().filter(|f| f.belongs(&saved)).collect();
                if selected.len() != saved.count {
                    return Err(WorkspaceError::Conflict);
                }
                let (a, b) = selected.split_at(at);
                let base = &self.recent[i].title;
                let title = |n| {
                    if base.is_empty() {
                        format!("{} · {n}", self.recent[i].info.dates)
                    } else {
                        format!("{base} · {n}")
                    }
                };
                let next = self.next_id();
                let one = make_shoot(&saved, a, next, title(1))?;
                let two = make_shoot(&saved, b, next.saturating_add(1), title(2))?;
                self.recent.splice(i..=i, [one, two]);
                self.refresh(t)?;
            }
            WorkspaceAction::Merge(_, other) => {
                let j = self.position(&other)?;
                let second = &self.recent[j].workspace;
                if !saved.can_merge(second) {
                    return Err(WorkspaceError::Conflict);
                }
                let all = frames(&saved, t)?;
                let selected: Vec<_> = all
                    .iter()
                    .filter(|f| f.belongs(&saved) || f.belongs(second))
                    .collect();
                if selected.len() != saved.count + second.count {
                    return Err(WorkspaceError::Conflict);
                }
                let title = &self.recent[i].title;
                let original = title
                    .strip_suffix(" · 1")
                    .filter(|name| self.recent[j].title == format!("{name} · 2"));
                let mut merged = make_shoot(
                    &saved,
                    &selected,
                    self.next_id(),
                    original.unwrap_or(title).to_owned(),
                )?;
                if saved.linked_folder() != second.linked_folder()
                    && let Some(c) = &mut merged.workspace.origin.card
                {
                    c.linked = None;
                }
                self.recent.remove(i.max(j));
                self.recent[i.min(j)] = merged;
                self.refresh(t)?;
            }
            WorkspaceAction::ClearPreviews(_) => {
                let card = saved.card_id().ok_or(WorkspaceError::Conflict)?;
                let list = frames(&saved, t)?;
                for frame in list.iter().filter(|f| f.size > 0 && f.belongs(&saved)) {
                    if t.is_cancelled() {
                        break;
                    }
                    let root = saved.origin.dcim().ok_or(WorkspaceError::Conflict)?;
                    let relative = frame
                        .path
                        .strip_prefix(root)
                        .map_err(|_| WorkspaceError::Conflict)?;
                    super::smart::discard(card, relative)?;
                }
                self.refresh(t)?;
            }
        }
        Ok(())
    }
}
