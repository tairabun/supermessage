//! Reaction state by row number. Messages writes every add and removal as a new `chat.db` row, so
//! the highest row for a sender and message part is its current state, whatever order rows are
//! read in; backfill reads newest first, so a removal is kept (inactive) to outrank older adds.

use sm_source::model::{ReactionKind, RowId, UnixMs};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reaction<'a> {
    pub target_guid: &'a str,
    pub part: u16,
    pub kind: ReactionKind,
    /// `Some` exactly when `kind` is `Emoji`.
    pub emoji: Option<&'a str>,
    /// `false` for a removal.
    pub active: bool,
    pub rowid: RowId,
    pub at: UnixMs,
}

/// Whether row `incoming` replaces the stored state, which came from row `stored`.
pub fn supersedes(stored: Option<RowId>, incoming: RowId) -> bool {
    stored.is_none_or(|stored| incoming > stored)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reaction(rowid: RowId, kind: ReactionKind, active: bool) -> Reaction<'static> {
        Reaction {
            target_guid: "target",
            part: 0,
            kind,
            emoji: None,
            active,
            rowid,
            at: rowid,
        }
    }

    fn permutations<T: Clone>(items: &[T]) -> Vec<Vec<T>> {
        if items.is_empty() {
            return vec![Vec::new()];
        }
        (0..items.len())
            .flat_map(|i| {
                let mut rest = items.to_vec();
                let first = rest.remove(i);
                permutations(&rest).into_iter().map(move |mut tail| {
                    tail.insert(0, first.clone());
                    tail
                })
            })
            .collect()
    }

    #[test]
    fn the_highest_row_wins_in_every_order() {
        let rows = [
            reaction(1, ReactionKind::Love, true),
            reaction(2, ReactionKind::Love, false),
            reaction(3, ReactionKind::Like, true),
            reaction(4, ReactionKind::Like, false),
        ];
        for end in 1..=rows.len() {
            for order in permutations(&rows[..end]) {
                let mut stored: Option<Reaction> = None;
                for row in order {
                    if supersedes(stored.as_ref().map(|s| s.rowid), row.rowid) {
                        stored = Some(row);
                    }
                }
                assert_eq!(stored.as_ref(), Some(&rows[end - 1]));
            }
        }
    }
}
