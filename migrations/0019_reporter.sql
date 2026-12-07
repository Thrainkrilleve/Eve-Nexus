-- Background checks (a port of Reporter, aa-reporter 0.17.1) and blacklisting. reporter/*.rs.
--
-- Checks read Sovrel's own detail tables and write findings. The report is built from the
-- findings when it is viewed; whether a counterparty is on Sovrel is decided then, never stored.

-- Kill parties as they were on the kill: [[character, corporation, alliance], ...] per attacker.
-- NULL for killmails read before this column existed; those are read again.
ALTER TABLE killmails ADD COLUMN parties JSONB;

CREATE TABLE reporter_findings (
    id                BIGSERIAL   PRIMARY KEY,
    account_id        UUID        NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    -- NULL for findings about the account as a whole (a contact watched on several characters).
    character_id      BIGINT      REFERENCES characters(character_id) ON DELETE CASCADE,
    check_name        TEXT        NOT NULL,
    subject_id        BIGINT,
    severity          SMALLINT    NOT NULL,   -- 10 low, 20 medium, 30 high
    evidence          JSONB       NOT NULL,
    dedup_key         TEXT        NOT NULL UNIQUE,
    first_seen        TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_seen         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    status            TEXT        NOT NULL DEFAULT 'new' CHECK (status IN ('new', 'expected', 'dismissed')),
    status_changed_by UUID        REFERENCES accounts(id) ON DELETE SET NULL,
    status_changed_at TIMESTAMPTZ,
    status_note       TEXT        NOT NULL DEFAULT ''
);
CREATE INDEX idx_findings_account ON reporter_findings (account_id, status);
CREATE INDEX idx_findings_subject ON reporter_findings (check_name, subject_id);
CREATE INDEX idx_findings_last_seen ON reporter_findings (last_seen);

-- How far each character has been checked. ESI journal ref IDs and mail IDs only grow, so new
-- rows are those above the last one seen.
CREATE TABLE reporter_checkpoints (
    character_id    BIGINT      PRIMARY KEY REFERENCES characters(character_id) ON DELETE CASCADE,
    last_journal_ref BIGINT     NOT NULL DEFAULT 0,
    last_mail_id    BIGINT      NOT NULL DEFAULT 0,
    -- Data-health problems seen on the previous run. One is only reported when it shows up twice
    -- in a row, so a sweep in progress doesn't look like stale data.
    health_pending  JSONB       NOT NULL DEFAULT '[]',
    last_run        TIMESTAMPTZ
);

-- Manual hostile and friendly entries (Admin → Background checks → Lists). They override
-- standings and blacklists.
CREATE TABLE reporter_list_entries (
    id          BIGSERIAL   PRIMARY KEY,
    list_name   TEXT        NOT NULL CHECK (list_name IN ('hostile', 'friendly')),
    entity_id   BIGINT      NOT NULL,
    entity_type TEXT        NOT NULL CHECK (entity_type IN ('character', 'corporation', 'alliance')),
    name        TEXT        NOT NULL,
    note        TEXT        NOT NULL DEFAULT '',
    added_by    UUID        REFERENCES accounts(id) ON DELETE SET NULL,
    added_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (list_name, entity_id)
);

-- Blacklists. 'alliance': copied from the alliance Google Sheet (names resolved to IDs; NULL when
-- not found). 'sovrel': added in Sovrel, by blacklisting an account or an entity.
CREATE TABLE blacklist_entries (
    id           BIGSERIAL   PRIMARY KEY,
    source       TEXT        NOT NULL CHECK (source IN ('alliance', 'sovrel')),
    entity_id    BIGINT,
    entity_type  TEXT        NOT NULL CHECK (entity_type IN ('character', 'corporation', 'alliance')),
    name         TEXT        NOT NULL,
    main_name    TEXT        NOT NULL DEFAULT '',
    -- Player-facing text: always escaped when shown.
    reason       TEXT        NOT NULL DEFAULT '',
    added_by     TEXT        NOT NULL DEFAULT '',
    added_on     TEXT        NOT NULL DEFAULT '',
    verification TEXT        NOT NULL DEFAULT '',
    -- 0 anyone with access, 1 restricted, 2 ultra restricted (who may read the reason).
    restriction  SMALLINT    NOT NULL DEFAULT 0,
    -- 'sovrel' entries for a blacklisted account's characters: the owner hash, so a character
    -- sold to someone else (new owner hash) is released.
    owner_hash   TEXT,
    account_id   UUID        REFERENCES accounts(id) ON DELETE SET NULL,
    added_by_account UUID    REFERENCES accounts(id) ON DELETE SET NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_blacklist_entity ON blacklist_entries (source, entity_id);
CREATE UNIQUE INDEX idx_blacklist_sovrel_entity ON blacklist_entries (entity_id) WHERE source = 'sovrel';

ALTER TABLE accounts ADD COLUMN blacklisted_at TIMESTAMPTZ;

-- Name -> EVE ID cache for the alliance sheet (public ESI /universe/ids). entity_id NULL: not found.
CREATE TABLE reporter_resolved_names (
    name       TEXT        NOT NULL,   -- lower case
    category   TEXT        NOT NULL,
    entity_id  BIGINT,
    checked_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (name, category)
);

-- Public ESI data on counterparties who aren't on Sovrel: corp, alliance, birthday, corp history
-- ([[corporation_id, "start ISO"], ...], oldest first). Filled in small batches, never on page load.
CREATE TABLE reporter_lookups (
    character_id   BIGINT      PRIMARY KEY,
    name           TEXT        NOT NULL DEFAULT '',
    corporation_id BIGINT,
    alliance_id    BIGINT,
    birthday       TIMESTAMPTZ,
    corp_history   JSONB       NOT NULL DEFAULT '[]',
    fetched_at     TIMESTAMPTZ,
    error          TEXT        NOT NULL DEFAULT ''
);
CREATE INDEX idx_lookups_fetched ON reporter_lookups (fetched_at);

-- Report rules (patterns are data; wording of evidence is code).
CREATE TABLE reporter_patterns (
    key        TEXT     PRIMARY KEY,
    enabled    BOOLEAN  NOT NULL DEFAULT TRUE,
    requires   JSONB    NOT NULL DEFAULT '[]',
    boosted_by JSONB    NOT NULL DEFAULT '{}',
    group_by   TEXT     NOT NULL CHECK (group_by IN ('counterparty', 'subject', 'finding', 'user')),
    relation   TEXT     NOT NULL DEFAULT '' CHECK (relation IN ('', 'none', 'other')),
    base_score SMALLINT NOT NULL DEFAULT 40,
    templates  JSONB    NOT NULL DEFAULT '[]',
    ask        TEXT     NOT NULL DEFAULT '',
    clears_if  TEXT     NOT NULL DEFAULT '',
    -- Patterns are tried in this order; an earlier one takes the findings it uses.
    position   SMALLINT NOT NULL DEFAULT 100
);
-- The public repository ships no report rules: like the checks (reporter/checks.rs), they are
-- kept private. Add rows (in a new migration) together with your own checks.

-- Each account's report in brief, so Members and the overview can rank without building reports.
CREATE TABLE reporter_summaries (
    account_id UUID        PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    high       INTEGER     NOT NULL DEFAULT 0,
    medium     INTEGER     NOT NULL DEFAULT 0,
    background INTEGER     NOT NULL DEFAULT 0,
    raw        INTEGER     NOT NULL DEFAULT 0,
    applicant  BOOLEAN     NOT NULL DEFAULT TRUE,
    top        TEXT        NOT NULL DEFAULT '',
    latest     TIMESTAMPTZ,
    built_at   TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Report items posted to Discord once each, and every High/Medium item seen (for the digest).
-- An item is the same while its account, pattern and names are.
CREATE TABLE reporter_alerts_sent (
    key         TEXT        PRIMARY KEY,
    account_id  UUID        NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    pattern_key TEXT        NOT NULL,
    text        TEXT        NOT NULL,
    sent_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    posted      BOOLEAN     NOT NULL DEFAULT TRUE   -- FALSE: recorded at the baseline, never posted
);
CREATE TABLE reporter_items_seen (
    key         TEXT        PRIMARY KEY,
    account_id  UUID        NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    pattern_key TEXT        NOT NULL,
    severity    TEXT        NOT NULL,
    text        TEXT        NOT NULL,
    first_seen  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_seen   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    baseline    BOOLEAN     NOT NULL DEFAULT FALSE
);
CREATE INDEX idx_items_seen_last ON reporter_items_seen (last_seen);

-- HR: where each applicant (an account in no State or the default State) stands in review.
CREATE TABLE hr_reviews (
    account_id UUID        PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    status     TEXT        NOT NULL DEFAULT 'new'
                           CHECK (status IN ('new', 'claimed', 'approved', 'rejected')),
    claimed_by UUID        REFERENCES accounts(id) ON DELETE SET NULL,
    note       TEXT        NOT NULL DEFAULT '',
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

INSERT INTO permissions (code, description) VALUES
    ('reporter.manage', 'Background checks: hostile and friendly lists, report rules, thresholds, alerts, the alliance blacklist sheet'),
    ('blacklist.manage', 'Blacklist and un-blacklist accounts, characters, corporations and alliances'),
    ('blacklist.view_restricted', 'Read blacklist reasons marked restricted'),
    ('blacklist.view_ultra_restricted', 'Read blacklist reasons marked ultra restricted')
ON CONFLICT (code) DO NOTHING;
