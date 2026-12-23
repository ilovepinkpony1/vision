-- Migration 10: the cost of the whole session at the end of a turn (sections 5 and 7.4 of
-- docs/design.md).
--
-- Claude Code gives the cost of a session from its first turn. `session_cost_usd` keeps that
-- total, and `cost_usd` holds only what the turn added to it. It is NULL for a turn on Codex,
-- whose cost is its own from the start.
--
-- `cost_usd` of a turn from before this migration holds the total. The new column takes it, so
-- that the next turn of the same session can subtract it. `cost_usd` of those rows stays.

ALTER TABLE turns ADD COLUMN session_cost_usd REAL;
UPDATE turns SET session_cost_usd = cost_usd;
