PRAGMA foreign_keys=ON;
PRAGMA trusted_schema=OFF;
PRAGMA temp_store=MEMORY;
CREATE TABLE IF NOT EXISTS packs(
    id TEXT PRIMARY KEY, version TEXT NOT NULL, manifest TEXT NOT NULL,
    fingerprint TEXT NOT NULL, imported_at INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE TABLE IF NOT EXISTS entries(
    docid INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE,
    pack_id TEXT NOT NULL REFERENCES packs(id) ON DELETE CASCADE,
    kind TEXT NOT NULL, original TEXT NOT NULL, retired INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS pack_entries ON entries(pack_id, kind);
CREATE TABLE IF NOT EXISTS embeddings(
    entry_id TEXT NOT NULL REFERENCES entries(id) ON DELETE CASCADE,
    space TEXT NOT NULL, model_sha256 TEXT NOT NULL, vector BLOB NOT NULL,
    PRIMARY KEY(entry_id, space)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS overrides(
    id TEXT PRIMARY KEY REFERENCES entries(id) ON DELETE CASCADE,
    current TEXT NOT NULL, vector BLOB, edited_at INTEGER NOT NULL DEFAULT(unixepoch())
);
CREATE TABLE IF NOT EXISTS bindings(
    sound TEXT PRIMARY KEY, entry_id TEXT NOT NULL REFERENCES entries(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS bound_entries ON bindings(entry_id);
CREATE VIRTUAL TABLE IF NOT EXISTS words USING fts5(
    title, aliases, tags, library, description, roles,
    tokenize='unicode61 remove_diacritics 2'
);
PRAGMA user_version=1;
