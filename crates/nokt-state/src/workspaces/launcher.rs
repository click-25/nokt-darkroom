//! Presentation of a source is independent of how many scopes are saved for it.
use super::{ConnectedCard, OpenRequest, WorkspaceCard};
use std::collections::HashSet;

#[derive(Default)]
pub struct Launcher {
    pub history: Vec<WorkspaceCard>,
    pub connected: Vec<ConnectedCard>,
}

pub struct CardShortcut<'a> {
    pub card: &'a ConnectedCard,
    pub last: Option<&'a WorkspaceCard>,
}

impl CardShortcut<'_> {
    pub fn resume_first(&self) -> bool {
        self.card.added == 0 && self.last.is_some()
    }
}

impl Launcher {
    pub fn cards(&self) -> impl Iterator<Item = CardShortcut<'_>> {
        let mut cards: Vec<_> =
            self.connected
                .iter()
                .map(|card| {
                    let index = self.history.iter().position(|row| {
                        !row.info.hidden && row.workspace.card_id() == Some(card.id())
                    });
                    let order = (card.added == 0, index.unwrap_or(usize::MAX));
                    (
                        order,
                        CardShortcut {
                            card,
                            last: index.map(|i| &self.history[i]),
                        },
                    )
                })
                .collect();
        // New work first, then the card that was last in use. A second
        // mounted drive should not hide the shortcut to yesterday's edits.
        cards.sort_by_key(|(order, _)| *order);
        cards.into_iter().map(|(_, choice)| choice)
    }

    /// Every mounted card has a dedicated entry. For disconnected cards keep
    /// only the last explicit visit, without changing any saved browsing scope.
    pub fn recent(&self) -> impl Iterator<Item = &WorkspaceCard> {
        let mut seen: HashSet<_> = self.connected.iter().map(ConnectedCard::id).collect();
        self.history
            .iter()
            .filter(move |row| {
                !row.info.hidden && row.workspace.card_id().is_none_or(|id| seen.insert(id))
            })
            .take(3)
    }

    /// Resolve by device, never by the position of a row in an earlier scan.
    pub fn open_card(&self, device: &str) -> Option<OpenRequest> {
        self.connected
            .iter()
            .find(|card| card.id().to_string() == device)
            .map(ConnectedCard::open)
    }
}
