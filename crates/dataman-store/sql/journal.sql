-- journal.db schema, version 1. Every table is STRICT.
-- Paths are complete and never refer to catalog row numbers.

CREATE TABLE volume (
  id         INTEGER PRIMARY KEY,
  stable_key TEXT NOT NULL UNIQUE,
  label      TEXT
) STRICT;

CREATE TABLE plan (
  id           BLOB    PRIMARY KEY CHECK (length(id) = 16),
  kind         INTEGER NOT NULL,
  state        INTEGER NOT NULL,
  revision     INTEGER NOT NULL,
  created_ms   INTEGER NOT NULL,
  cataloged_ms INTEGER NOT NULL,
  config_json  TEXT    NOT NULL CHECK (json_valid(config_json)),
  app_version  TEXT    NOT NULL
) STRICT;

CREATE TABLE operation (
  id             INTEGER PRIMARY KEY,
  command        INTEGER NOT NULL,
  source         INTEGER NOT NULL,
  mcp_access     INTEGER,
  parent_id      INTEGER REFERENCES operation(id) ON DELETE SET NULL,
  resumes_id     INTEGER REFERENCES operation(id) ON DELETE SET NULL,
  undoes_id      INTEGER REFERENCES operation(id) ON DELETE SET NULL,
  plan_id        BLOB    REFERENCES plan(id) ON DELETE SET NULL,
  settings_json  TEXT    NOT NULL CHECK (json_valid(settings_json)),
  status         INTEGER NOT NULL,
  process_id     INTEGER NOT NULL,
  process_start_ms INTEGER NOT NULL,
  started_ms     INTEGER NOT NULL,
  updated_ms     INTEGER NOT NULL,
  finished_ms    INTEGER,
  active_ms      INTEGER,
  files_seen     INTEGER NOT NULL DEFAULT 0,
  files_changed  INTEGER NOT NULL DEFAULT 0,
  files_skipped  INTEGER NOT NULL DEFAULT 0,
  files_failed   INTEGER NOT NULL DEFAULT 0,
  bytes_read     INTEGER NOT NULL DEFAULT 0,
  bytes_changed  INTEGER NOT NULL DEFAULT 0,
  bytes_freed    INTEGER NOT NULL DEFAULT 0,
  result_json    TEXT CHECK (result_json IS NULL OR json_valid(result_json)),
  previous_json  TEXT CHECK (previous_json IS NULL OR json_valid(previous_json)),
  error_code     INTEGER,
  error_message  TEXT,
  details_removed_ms INTEGER,
  app_version    TEXT    NOT NULL
) STRICT;
CREATE INDEX operation_recent  ON operation(started_ms);
CREATE INDEX operation_plan    ON operation(plan_id) WHERE plan_id IS NOT NULL;
CREATE INDEX operation_parent  ON operation(parent_id) WHERE parent_id IS NOT NULL;
CREATE INDEX operation_resumes ON operation(resumes_id) WHERE resumes_id IS NOT NULL;
CREATE INDEX operation_undoes  ON operation(undoes_id) WHERE undoes_id IS NOT NULL;
CREATE INDEX operation_running ON operation(id) WHERE status = 0;

CREATE TABLE plan_group (
  id           INTEGER PRIMARY KEY,
  plan_id      BLOB    NOT NULL REFERENCES plan(id) ON DELETE CASCADE,
  title        TEXT    NOT NULL,
  reason       TEXT    NOT NULL,
  suggested_by INTEGER NOT NULL,
  confidence   INTEGER
) STRICT;
CREATE INDEX plan_group_plan ON plan_group(plan_id);

CREATE TABLE file_change (
  id             INTEGER PRIMARY KEY,
  plan_id        BLOB    NOT NULL REFERENCES plan(id) ON DELETE CASCADE,
  operation_id   INTEGER REFERENCES operation(id) ON DELETE SET NULL,
  group_id       INTEGER REFERENCES plan_group(id),
  sequence       INTEGER NOT NULL,
  depends_on     INTEGER,
  kind           INTEGER NOT NULL,
  approval       INTEGER NOT NULL DEFAULT 0,
  state          INTEGER NOT NULL DEFAULT 0,

  old_volume_id  INTEGER REFERENCES volume(id),
  old_path       BLOB,
  old_file_id    BLOB,
  old_size       INTEGER,
  old_mtime_ns   INTEGER,
  old_sha256     BLOB CHECK (old_sha256 IS NULL OR length(old_sha256) = 32),
  old_meta_json  TEXT CHECK (old_meta_json IS NULL OR json_valid(old_meta_json)),

  new_volume_id  INTEGER REFERENCES volume(id),
  new_path       BLOB,
  new_file_id    BLOB,
  new_size       INTEGER,
  new_mtime_ns   INTEGER,
  new_sha256     BLOB CHECK (new_sha256 IS NULL OR length(new_sha256) = 32),
  trash_path     BLOB,
  keeper_path    BLOB,
  clash_style    INTEGER,

  old_path_key   INTEGER,
  new_path_key   INTEGER,
  file_key       INTEGER,

  undo_state     INTEGER NOT NULL DEFAULT 0,
  undo_reason    INTEGER,
  undone_by      INTEGER,
  error_code     INTEGER,
  error_message  TEXT,
  started_ms     INTEGER,
  finished_ms    INTEGER,
  CHECK (old_path IS NOT NULL OR new_path IS NOT NULL)
) STRICT;
CREATE UNIQUE INDEX file_change_plan      ON file_change(plan_id, sequence);
CREATE INDEX file_change_operation ON file_change(operation_id) WHERE operation_id IS NOT NULL;
CREATE INDEX file_change_group     ON file_change(group_id) WHERE group_id IS NOT NULL;
CREATE INDEX file_change_open      ON file_change(plan_id) WHERE state IN (1, 5);
CREATE INDEX file_change_old_path  ON file_change(old_path_key);
CREATE INDEX file_change_new_path  ON file_change(new_path_key);
CREATE INDEX file_change_file      ON file_change(file_key);

CREATE TABLE approval (
  id          INTEGER PRIMARY KEY,
  plan_id     BLOB    NOT NULL REFERENCES plan(id) ON DELETE CASCADE,
  revision    INTEGER NOT NULL,
  plan_digest BLOB    NOT NULL CHECK (length(plan_digest) = 32),
  channel     INTEGER NOT NULL,
  given_ms    INTEGER NOT NULL,
  used_ms     INTEGER
) STRICT;

CREATE TABLE stage (
  plan_id    BLOB    NOT NULL REFERENCES plan(id),
  volume_id  INTEGER NOT NULL REFERENCES volume(id),
  path       BLOB    NOT NULL,
  removed_ms INTEGER,
  PRIMARY KEY (plan_id, path)
) STRICT, WITHOUT ROWID;

CREATE TABLE patch (
  id              INTEGER PRIMARY KEY,
  patch_path      BLOB    NOT NULL UNIQUE,
  keeper_path     BLOB    NOT NULL,
  keeper_sha256   BLOB    NOT NULL,
  original_sha256 BLOB    NOT NULL,
  keeper_clone    BLOB,
  verified_ms     INTEGER NOT NULL
) STRICT;
CREATE INDEX patch_keeper ON patch(keeper_sha256);

CREATE TABLE wizard (
  id           INTEGER PRIMARY KEY,
  command      INTEGER NOT NULL,
  step         INTEGER NOT NULL,
  answers_json TEXT    NOT NULL CHECK (json_valid(answers_json)),
  updated_ms   INTEGER NOT NULL
) STRICT;
