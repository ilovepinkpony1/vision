-- Migration 9: the hash of the parts of a journal entry that the Librarian files (section 17
-- of docs/design.md).
--
-- `wiki_hash` is the SHA-256 of the entry text with no outcome word, no cost, and of the
-- section Outcome only the end of the ticket. An event after a turn, such as its next step or a
-- flag, changes only the other parts: the entry is written again, but it does not wait for the
-- Librarian again. An entry waits while `filed_hash` differs from `wiki_hash`, or from `hash`
-- in a row that no write gave a `wiki_hash` yet. `hash` stays the hash of the whole text, for
-- the archive. No row changes.

ALTER TABLE journal ADD COLUMN wiki_hash TEXT;
