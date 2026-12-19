//! The reads of the Inspector (section 11.9): the events of a window of time.
//! Each one reads only, and the Inspector keeps its runs in `events`, as the Curator does:
//! `inspector-started:<turn>`, `inspector-applied:<turn>`, and `inspector-failed:<turn>`.

use anyhow::Result;
use rusqlite::params_from_iter;
use serde::Serialize;

use super::events::EventRow;
use super::Ledger;

/// The turns of one step and one agent in a window of time.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct StepCost {
    pub step: String,
    pub agent: String,
    pub turns: i64,
    /// The turns that ended as failed.
    pub failed: i64,
    pub cost_usd: f64,
}

/// The marks `?1, ?2, ...` for `n` values, from the mark `first`.
fn marks(first: usize, n: usize) -> String {
    (first..first + n)
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(", ")
}

impl Ledger {
    /// The events of these kinds from the time `since`, oldest first: at most the `limit`
    /// newest ones.
    pub fn events_since(&self, kinds: &[&str], since: &str, limit: u32) -> Result<Vec<EventRow>> {
        if kinds.is_empty() {
            return Ok(Vec::new());
        }
        let sql = format!(
            "SELECT id, at, actor, ticket, kind, detail, external_id FROM events
             WHERE at >= ?1 AND kind IN ({}) ORDER BY id DESC LIMIT {limit}",
            marks(2, kinds.len())
        );
        let mut stmt = self.conn().prepare(&sql)?;
        let values = std::iter::once(since).chain(kinds.iter().copied());
        let rows = stmt.query_map(params_from_iter(values), |row| {
            Ok(EventRow {
                id: row.get(0)?,
                at: row.get(1)?,
                actor: row.get(2)?,
                ticket: row.get(3)?,
                kind: row.get(4)?,
                detail: row.get(5)?,
                external_id: row.get(6)?,
            })
        })?;
        let mut rows: Vec<EventRow> = rows.collect::<rusqlite::Result<_>>()?;
        rows.reverse();
        Ok(rows)
    }

    /// The number of events of these kinds after the time `after`.
    pub fn count_events_after(&self, kinds: &[&str], after: &str) -> Result<i64> {
        if kinds.is_empty() {
            return Ok(0);
        }
        let sql = format!(
            "SELECT count(*) FROM events WHERE at > ?1 AND kind IN ({})",
            marks(2, kinds.len())
        );
        let values = std::iter::once(after).chain(kinds.iter().copied());
        Ok(self
            .conn()
            .query_row(&sql, params_from_iter(values), |row| row.get(0))?)
    }

    /// The turns that started at the time `since` or later, by step and agent, the highest cost
    /// first: at most `limit` rows.
    pub fn step_costs_since(&self, since: &str, limit: u32) -> Result<Vec<StepCost>> {
        let mut stmt = self.conn().prepare(
            "SELECT coalesce(step, ''), coalesce(agent, ''), count(*),
                    coalesce(sum(status = 'failed'), 0), coalesce(sum(cost_usd), 0.0)
             FROM turns WHERE started >= ?1 GROUP BY 1, 2 ORDER BY 5 DESC, 1, 2 LIMIT ?2",
        )?;
        let rows = stmt.query_map(rusqlite::params![since, limit], |row| {
            Ok(StepCost {
                step: row.get(0)?,
                agent: row.get(1)?,
                turns: row.get(2)?,
                failed: row.get(3)?,
                cost_usd: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::Event;

    fn add(ledger: &Ledger, at: &str, kind: &str) {
        let mut event = Event::now("tick", kind);
        event.at = at.to_string();
        ledger.add_event(&event).unwrap();
    }

    #[test]
    fn the_events_of_a_window_come_oldest_first_and_only_of_the_kinds() {
        let ledger = Ledger::open_in_memory().unwrap();
        add(&ledger, "2026-11-01T10:00:00Z", "flag");
        add(&ledger, "2026-11-02T10:00:00Z", "flag");
        add(&ledger, "2026-11-02T11:00:00Z", "step");
        add(&ledger, "2026-11-03T10:00:00Z", "retry");
        let rows = ledger
            .events_since(&["flag", "retry"], "2026-11-02T00:00:00Z", 10)
            .unwrap();
        let kinds: Vec<(&str, &str)> = rows
            .iter()
            .map(|r| (r.at.as_str(), r.kind.as_str()))
            .collect();
        assert_eq!(
            kinds,
            [
                ("2026-11-02T10:00:00Z", "flag"),
                ("2026-11-03T10:00:00Z", "retry")
            ]
        );
        // The limit keeps the newest ones.
        let last = ledger
            .events_since(&["flag", "retry"], "2026-11-01T00:00:00Z", 1)
            .unwrap();
        assert_eq!(last.len(), 1);
        assert_eq!(last[0].kind, "retry");
        assert_eq!(
            ledger
                .count_events_after(&["flag"], "2026-11-01T10:00:00Z")
                .unwrap(),
            1
        );
        assert!(ledger.events_since(&[], "2026", 5).unwrap().is_empty());
    }
}
