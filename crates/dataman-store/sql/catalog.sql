-- catalog.db schema, version 1. Every table is STRICT.
-- Paths are stored as exact bytes.

CREATE TABLE device (
  id            INTEGER PRIMARY KEY,
  stable_key    TEXT    NOT NULL UNIQUE,
  label         TEXT,
  class         INTEGER NOT NULL CHECK (class BETWEEN 0 AND 6),
  fs_type       TEXT    NOT NULL,
  mount_path    BLOB    NOT NULL,
  capabilities  INTEGER NOT NULL,
  total_bytes   INTEGER,
  free_bytes    INTEGER,
  first_seen_ms INTEGER NOT NULL,
  last_seen_ms  INTEGER NOT NULL
) STRICT;

CREATE TABLE scan (
  id           INTEGER PRIMARY KEY,
  started_ms   INTEGER NOT NULL,
  finished_ms  INTEGER,
  state        INTEGER NOT NULL CHECK (state BETWEEN 0 AND 4),
  config_json  TEXT    NOT NULL CHECK (json_valid(config_json)),
  app_version  TEXT    NOT NULL,
  files_seen   INTEGER NOT NULL DEFAULT 0,
  bytes_seen   INTEGER NOT NULL DEFAULT 0,
  bytes_hashed INTEGER NOT NULL DEFAULT 0
) STRICT;

CREATE TABLE scan_root (
  scan_id   INTEGER NOT NULL REFERENCES scan(id) ON DELETE CASCADE,
  device_id INTEGER NOT NULL REFERENCES device(id),
  path      BLOB    NOT NULL,
  PRIMARY KEY (scan_id, path)
) STRICT, WITHOUT ROWID;

CREATE TABLE mime (
  id   INTEGER PRIMARY KEY,
  name TEXT NOT NULL UNIQUE
) STRICT;

CREATE TABLE content (
  id               INTEGER PRIMARY KEY,
  sha256           BLOB    NOT NULL CHECK (length(sha256) = 32),
  sha256_key       INTEGER NOT NULL,
  size             INTEGER NOT NULL CHECK (size >= 0),
  header           BLOB    NOT NULL CHECK (length(header) <= 16),
  entropy_milli    INTEGER NOT NULL CHECK (entropy_milli BETWEEN 0 AND 8000),
  sample_permille  INTEGER,
  sniffed_mime_id  INTEGER REFERENCES mime(id),
  raw_hash         BLOB,
  raw_hash_status  INTEGER NOT NULL,
  type_hash_status INTEGER NOT NULL DEFAULT 0,
  analysis_version INTEGER NOT NULL,
  media_json       TEXT CHECK (media_json IS NULL OR json_valid(media_json))
) STRICT;

CREATE INDEX content_key ON content(sha256_key);
CREATE INDEX content_type_hash_open ON content(id) WHERE type_hash_status IN (1, 3);
CREATE TRIGGER content_unique BEFORE INSERT ON content
WHEN EXISTS (SELECT 1 FROM content WHERE sha256_key = NEW.sha256_key AND sha256 = NEW.sha256)
BEGIN SELECT RAISE(ABORT, 'duplicate content'); END;

CREATE TABLE similarity (
  content_id   INTEGER NOT NULL REFERENCES content(id) ON DELETE CASCADE,
  algorithm    INTEGER NOT NULL,
  part         INTEGER NOT NULL DEFAULT 0,
  algo_version INTEGER NOT NULL,
  quality      INTEGER,
  hash         BLOB    NOT NULL,
  PRIMARY KEY (content_id, algorithm, part)
) STRICT, WITHOUT ROWID;

CREATE TABLE archive (
  content_id     INTEGER PRIMARY KEY REFERENCES content(id) ON DELETE CASCADE,
  format         INTEGER NOT NULL,
  encryption     INTEGER NOT NULL,
  status         INTEGER NOT NULL,
  member_count   INTEGER,
  expanded_bytes INTEGER
) STRICT;

CREATE TABLE directory (
  id              INTEGER PRIMARY KEY,
  device_id       INTEGER REFERENCES device(id),
  archive_id      INTEGER REFERENCES archive(content_id) ON DELETE CASCADE,
  parent_id       INTEGER REFERENCES directory(id) ON DELETE CASCADE,
  name            BLOB    NOT NULL,
  file_id         BLOB,
  mtime_ns        INTEGER,
  origin          INTEGER NOT NULL,
  unit_kind       INTEGER NOT NULL DEFAULT 0,
  listed_scan_id  INTEGER,
  rollup_files    INTEGER,
  rollup_bytes    INTEGER,
  CHECK ((device_id IS NULL) <> (archive_id IS NULL))
) STRICT;
CREATE UNIQUE INDEX directory_child ON directory(parent_id, name) WHERE parent_id IS NOT NULL;
CREATE UNIQUE INDEX directory_root  ON directory(device_id, name) WHERE parent_id IS NULL AND device_id IS NOT NULL;
CREATE UNIQUE INDEX directory_archive_root ON directory(archive_id) WHERE parent_id IS NULL AND archive_id IS NOT NULL;

CREATE TABLE entry (
  id             INTEGER PRIMARY KEY,
  directory_id   INTEGER NOT NULL REFERENCES directory(id) ON DELETE CASCADE,
  name           BLOB    NOT NULL,
  kind           INTEGER NOT NULL,
  size           INTEGER NOT NULL CHECK (size >= 0),
  allocated      INTEGER,
  mtime_ns       INTEGER,
  ctime_ns       INTEGER,
  btime_ns       INTEGER,
  atime_ns       INTEGER,
  file_id        BLOB,
  link_count     INTEGER,
  mode           INTEGER,
  owner_id       TEXT,
  group_id       TEXT,
  flags          INTEGER NOT NULL DEFAULT 0,
  content_id     INTEGER REFERENCES content(id),
  mime_id        INTEGER REFERENCES mime(id),
  class          INTEGER NOT NULL DEFAULT 0,
  origin         INTEGER NOT NULL DEFAULT 0,
  sensitivity    INTEGER NOT NULL DEFAULT 0,
  analysis_state INTEGER NOT NULL DEFAULT 0,
  presence       INTEGER NOT NULL DEFAULT 0,
  seen_scan_id   INTEGER NOT NULL,
  extra_json     TEXT CHECK (extra_json IS NULL OR json_valid(extra_json)),
  UNIQUE (directory_id, name)
) STRICT;
CREATE INDEX entry_content ON entry(content_id) WHERE content_id IS NOT NULL;
CREATE INDEX entry_size    ON entry(size);
CREATE INDEX entry_mime    ON entry(mime_id, size);
CREATE INDEX entry_linked  ON entry(file_id) WHERE link_count > 1;
CREATE INDEX entry_pending ON entry(id) WHERE analysis_state = 0;

CREATE TABLE similar_pair (
  content_a  INTEGER NOT NULL REFERENCES content(id) ON DELETE CASCADE,
  content_b  INTEGER NOT NULL REFERENCES content(id) ON DELETE CASCADE,
  algorithm  INTEGER NOT NULL,
  distance   INTEGER NOT NULL,
  PRIMARY KEY (content_a, content_b, algorithm),
  CHECK (content_a < content_b)
) STRICT, WITHOUT ROWID;

CREATE TABLE issue (
  id      INTEGER PRIMARY KEY,
  scan_id INTEGER NOT NULL REFERENCES scan(id) ON DELETE CASCADE,
  path    BLOB    NOT NULL,
  code    INTEGER NOT NULL,
  message TEXT    NOT NULL,
  at_ms   INTEGER NOT NULL
) STRICT;

CREATE TABLE watch_state (
  device_id    INTEGER NOT NULL REFERENCES device(id) ON DELETE CASCADE,
  root         BLOB    NOT NULL,
  backend      INTEGER NOT NULL,
  coverage     INTEGER NOT NULL,
  cursor       BLOB,
  last_full_ms INTEGER,
  PRIMARY KEY (device_id, root)
) STRICT, WITHOUT ROWID;
