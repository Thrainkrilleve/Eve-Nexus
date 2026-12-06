-- HR review notes were a single overwritten column. Each claim, release, decision and
-- reopen is now its own row. Updates are rejected; rows disappear only when the account
-- does (ON DELETE CASCADE), so a decision can be read back after the note on hr_reviews
-- shows only the latest line.

CREATE TABLE hr_review_events (
    id           BIGSERIAL   PRIMARY KEY,
    account_id   UUID        NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    actor_id     UUID        REFERENCES accounts(id) ON DELETE SET NULL,
    action       TEXT        NOT NULL,
    from_status  TEXT        NOT NULL,
    to_status    TEXT        NOT NULL,
    note         TEXT        NOT NULL DEFAULT '',
    created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_hr_review_events_account ON hr_review_events (account_id, id);

CREATE FUNCTION hr_review_events_block_update() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'hr_review_events is append-only (UPDATE rejected)';
END;
$$;

CREATE TRIGGER hr_review_events_no_update
    BEFORE UPDATE ON hr_review_events
    FOR EACH ROW EXECUTE FUNCTION hr_review_events_block_update();
