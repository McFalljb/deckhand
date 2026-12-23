//! What plugins keep: `plugin.store`, a set of keys with JSON values for each. It survives a power cut.

use super::Schema;

/// `plugin-store.db`.
pub const STORE: Schema = Schema { id: 0x4468_7073, steps: &[STORE_1] };

const STORE_1: &str = "
CREATE TABLE plugin (
  id TEXT PRIMARY KEY CHECK (id <> '')
) STRICT, WITHOUT ROWID;

CREATE TABLE item (
  plugin TEXT NOT NULL REFERENCES plugin (id) ON DELETE CASCADE,
  key    TEXT NOT NULL CHECK (key <> ''),
  value  TEXT NOT NULL CHECK (json_valid(value) AND instr(value, char(0)) = 0), -- (json_valid stops at a NUL)
  PRIMARY KEY (plugin, key)
) STRICT, WITHOUT ROWID;

-- Its data from before a new version was approved, for the user who goes back to the old one.
CREATE TABLE snapshot (
  id      INTEGER PRIMARY KEY,
  plugin  TEXT NOT NULL REFERENCES plugin (id) ON DELETE CASCADE,
  package BLOB NOT NULL CHECK (length(package) = 32), -- the hash of the version that wrote it
  at      INTEGER NOT NULL,
  UNIQUE (plugin, package)
) STRICT;

CREATE TABLE snapshot_item (
  snapshot INTEGER NOT NULL REFERENCES snapshot (id) ON DELETE CASCADE,
  key      TEXT NOT NULL CHECK (key <> ''),
  value    TEXT NOT NULL CHECK (json_valid(value) AND instr(value, char(0)) = 0),
  PRIMARY KEY (snapshot, key)
) STRICT, WITHOUT ROWID;
";
