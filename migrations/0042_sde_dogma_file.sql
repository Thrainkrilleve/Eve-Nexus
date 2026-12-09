-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- The fit simulator's data file (docs/design/fit-simulator.md): EVEShip.fit's patched SDE,
-- `sde.dat` from the npm package @eveshipfit/sde. The SDE sync fetches it; core-api loads it
-- into memory. One row; a new version replaces it only after it has loaded in the engine.

CREATE TABLE sde_dogma_file (
    id          SMALLINT PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    version     TEXT NOT NULL,
    sha256      TEXT NOT NULL,
    data        BYTEA NOT NULL,
    fetched_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
