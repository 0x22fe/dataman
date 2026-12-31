# dataman implementation plan

dataman catalogs files, finds duplicates and reorganizes folders. It runs as a TUI by default, as a CLI, or as a local MCP server. Evidence and test results are in the research notes.

**Two rules shape the design:**

- Nothing on your disk changes until you approve a saved plan. Each change is recorded before it happens, so a crash or power cut can be resumed, and most changes can be undone later.
- The interface never waits for disk, database or network work.

## 1. Decisions

### Decided by you

| Topic | Plan |
|---|---|
| Name clashes in organize | Rename only on a real clash, in a style you pick |
| Organize without hard links | Same drive: rename. Other drive: copy, verify the hash, then remove the original, with explicit approval |
| Near-duplicate patches | Always restore exact bytes; suggested only when they save meaningful space |
| Patches where the kept file can't be cloned | Allowed, with a clear warning |
| Saved passwords | Encrypted in the config under a master password |
| MCP | Access level chosen at launch, lowest by default |
| Git hook | Full build and tests on every commit |
| Live catalog | Whole system by default, asking for admin rights where needed |
| Video | ffmpeg if present, else byte-level matching; dataman offers to install it |
| HEIC photos | Compared visually, accepting the patent question |
| AI server | Never required; a small temporary one for development and tests |
| Releases | Unsigned GitHub binaries, x64 and arm64, for each OS |
| Project folders | Move as one unit |
| Languages | English, French, Spanish |
| History | Every operation recorded; undo by command, group or file |

### My choices, open to change

| Topic | Plan |
|---|---|
| Removing files | Trash by default; permanent deletion is a separate choice each time |
| RAR files | Pure-Rust reader, marked experimental, instead of the restrictively licensed UnRAR code |
| CLI language | Results, prompts and errors are translated. `--help`, command names, JSON, logs and MCP stay in English |
| ffmpeg source | Jellyfin's portable builds: the only source I found with one versioned release for all six targets |
| History kept | Per-file details for one year or 2 GB, whichever comes first; one-line summaries of changing commands forever |

**Other defaults:** built for 10 million files or more. Symlinks are never followed. Hard links to one file are not duplicates. Online-only cloud files get metadata only. Archives are never modified. AI servers see metadata, never contents.

## 2. Where the brief needs adjusting

| Brief | Problem | Plan |
|---|---|---|
| Keep one photo and store a similar one as a patch | Measured savings were usually 0–22% for edited photos, against nearly 100% for text and metadata-only edits | Build the patch first, show the real saving, suggest it only above a threshold |
| Build the new layout in a temp directory with hard links | Hard links can't cross volumes, and FAT and exFAT have none | Stage in a hidden folder on the same volume, else rename or copy as you decided |
| Organize never creates or deletes a file | Moving to another volume must copy and remove | Same-volume runs keep the promise; other volumes need separate approval |
| Live catalog covers all files on the system | It can only cover what your account may read, and every OS can drop events | Section 8, with rescans and an honest coverage report |
| Everything can be undone | Permanent deletions and emptied trash can't, unless another identical copy exists | Shown before approval and in the history |
| One read per file | Large media, video and some archives need a second read | Listed in section 4 |
| Estimate compression from entropy | Entropy predicted 30–42% where the real figure was 65–91% | Also compress a few small samples of each file |

## 3. Stack

| Need | Choice | Why |
|---|---|---|
| Language | Rust 1.101, edition 2024 | Current stable |
| CLI | clap 4.6 | Also generates completions and man pages |
| TUI | ratatui 0.30, crossterm 0.29, ratatui-image 12 | Mouse, all three OSes, image previews |
| Languages | Fluent files through i18n-embed 0.16, sys-locale | Handles plurals; a missing English text fails the build |
| Database | rusqlite 0.44 with bundled SQLite 3.55 | Avoids a corruption bug in copies older than 3.51.3 |
| Concurrency | Threads and bounded channels | Hashing and disk work are blocking. Only the MCP crate needs tokio |
| Logs | tracing 0.1, own rotating gzip writer | The common file writer neither compresses nor limits by size |
| MCP | rmcp 3.17 | Official SDK; supports current and older clients |
| HTTP | ureq 3.6 with rustls | Small, blocking, no OpenSSL |
| Similarity | TLSH; PDQ for images; Chromaprint for audio; MinHash for text | All permissively licensed. ssdeep is GPL |
| HEIC | heifer 1.12, decoding only | MIT/Apache, pure Rust, passed the test below |
| Archives | zip, tar, sevenz-rust2, rars, hadris-iso, flate2, zstd | All compiled for static Linux in my test |
| Patches | qbsdiff, zstd with a reference file | Exact round trips confirmed |
| Secrets | argon2 0.6, chacha20poly1305 0.11, zeroize | Standard, permissive; replaces the OS keychain |
| Trash | Own small module | The main crate was archived this month |

**HEIC test.** All 14 sample files decoded, including six iPhone photos. On the 12 full-size photos, the hash was 0–2 bits from a JPEG made with a different decoder; 31 is the match limit, and different photos were at least 112 apart. A 12-megapixel photo took about 0.1 s. It built for all six targets with no C code. 400 deliberately damaged files gave clean errors or an image, never a crash. The crate is under three months old, so it sits behind a small interface with `heif-oxide` (same matches, slower) as the fallback.

**Patent caveat, for the README too:** HEIC uses HEVC, which is covered by patents in some countries. The decoder's open-source licence doesn't grant patent rights. A build option leaves HEIC support out.

## 4. Architecture

```text
crates/
  dataman/            the binary: CLI parsing, starts TUI or MCP
  dataman-tui/        screens and wizards; no access to files or databases
  dataman-mcp/        MCP server (the only tokio user)
  dataman-engine/     catalog, plans, undo, dedupe, organize, consolidate, stats, classifiers
  dataman-worker/     queues per device, thread pools, cancellation, progress
  dataman-analyze/    single-pass reader, hashing, file types, similarity, archives, patches
  dataman-store/      SQLite databases, JSON config, secrets
  dataman-platform/   everything OS-specific, behind a FileSystem trait
  dataman-locale/     translated text, number and date formats
  dataman-log/        log writer, redaction, crash reports
  dataman-model/      shared types; no I/O
fuzz/                 fuzz targets
xtask/                developer tasks: hooks, AI test server, translation checks
```

- **Front ends hold no logic.** TUI, CLI and MCP all call `dataman-engine`, so they behave the same.
- **All file access goes through the `FileSystem` trait.** Tests swap in a version that fails, hangs or "crashes" at any step.
- **Only `dataman-platform` may use `unsafe`.** Every other crate of ours forbids it.
- **Locks:** one lock for cataloging, one for committing. Another dataman process can still read, show progress and record its own operations.

### Never freezing

```text
keyboard, mouse -> UI thread -> small command queue -> engine -> workers per device
                       ^                                             |
                       +-- latest progress, one page of results <----+
```

- **The UI thread only handles input and draws.** `dataman-tui` can't depend on the file or database crates, and a lint bans blocking calls there. Both are checked in CI.
- **Every queue has a size limit.** The UI never waits to send: if the queue is full it shows "busy". Progress is a single slot that workers overwrite, so a slow terminal can't hold up work, and work can't flood the terminal.
- **Database reads** run on their own threads, return one page at a time, and are cancelled when you move on.
- **Cancel** is acknowledged at once. Reads stop within 1 MB; a commit finishes its current batch first.

**When a read gets stuck** (dead network share, sleeping disk), the OS often can't cancel it. Each device has its own workers, so only that device waits.

| Stuck for | What happens |
|---|---|
| 2 seconds | "Waiting for NAS: 5 s" on the progress screen; other devices continue |
| 30 seconds | Choose: keep waiting, skip the file, or skip the device |
| 5 minutes, adjustable | The file is recorded as timed out and its worker is replaced. After four stuck workers, the device is marked unavailable |

Quitting never waits for a stuck read. A stuck *change* is never assumed to have failed: it is checked on disk before anything else happens to that file.

### One read, many results

A file is read once, in 1 MB blocks. Each block feeds the SHA-256, entropy, first 16 bytes, file type, compression samples and raw similarity hash. Files up to 64 MB stay in memory, so the type-specific hash (image, audio, text, document) and archive listing use the same bytes. A shared memory limit, 256 MB by default, covers all of this, including decoded pictures.

| Needs a second read | Why |
|---|---|
| Images, documents and most archives over 64 MB | They need to jump around in the file |
| Large audio files whose index is at the end | Same; most audio can be processed as it streams |
| Video | ffmpeg opens the file itself |
| Files that changed during the read | Retried once, then reported |
| Near-duplicate confirmation, previews, patches | Done later, only for files you review |
| The check before a permanent deletion | Deliberate: both copies are hashed again |

**Parallel work** is set per device:

| Device | Readers at once |
|---|---|
| Spinning disk | 1, in folder order |
| SSD | One per CPU core, up to 8 |
| Network | 2 |
| Unknown | Starts at 2, adds more only while speed improves |

**Measured on 1.7 GB with 4 cores and a fast disk:**

| Setup | Speed |
|---|---|
| 1 worker | 147 MB/s |
| 4 workers | 522 MB/s |
| 8 or 16 workers | About the same as 4 |
| 4 workers, raw similarity hash on the first 16 MB only | 819 MB/s |

The raw similarity hash is the bottleneck: 187 MB/s per core, against 1,529 for SHA-256. So it covers only the first 16 MB, and is skipped for compressed or encrypted data, where it says little. Reading once barely helped here, because the OS keeps recently read files in memory; expect the gain on slow or network disks and very large files. PR 6 adds benchmarks for all of this, and CI flags large slowdowns.

### Data folder

| OS | Location |
|---|---|
| macOS | `~/Library/Application Support/dataman` |
| Linux | `$XDG_DATA_HOME/dataman`, normally `~/.local/share/dataman` |
| Windows | `%LOCALAPPDATA%\dataman` |

```text
dataman/
  config.json          settings
  providers.json       LLM and decision-model servers
  secrets.json         passwords and API keys, encrypted
  schemes/<name>.json  organizational schemes
  profiles/<command>/<name>.json   saved wizard answers, including consolidate
  catalog.db           rebuildable index
  journal.db           operations, plans, approvals and every file change
  logs/                compressed logs and crash reports
  tools/ffmpeg/        ffmpeg, if you let dataman install it
  backups/  tmp/
```

The folder is private to the user. It is excluded by file identity, not just by path, so a symlink or second mount can't bring it back in. dataman refuses to put it on a network drive, where SQLite's WAL mode doesn't work.

## 5. Data model

### Why two databases

`catalog.db` can always be rebuilt by scanning again. `journal.db` can't: it holds your history and is what makes recovery and undo possible. Keeping them apart means a damaged catalog never puts your files at risk.

**Operations live in `journal.db`, not the catalog,** for three reasons:

- History must survive the catalog being rebuilt or deleted.
- A file change and the record of it must be saved in the same database transaction.
- The journal is flushed to disk on every commit; the catalog isn't, to keep scans fast.

| Setting | catalog.db | journal.db |
|---|---|---|
| Journal mode | WAL | WAL |
| `synchronous` | NORMAL | FULL, plus `fullfsync` on macOS |
| If damaged | Offer to rebuild | Stop all changes, keep the damaged file, restore the last backup, compare it with the disk. Read-only commands still work, with a warning |
| Backup | None | Before each migration and after each commit that changed files |

**Writing:** one writer thread per database takes typed messages from a bounded queue. Catalog rows go in batches of up to 20,000 or once a second. Readers use separate connections.

**Types:** every table is `STRICT`. Codes such as `class` map to Rust enums. Paths are stored as exact bytes (WTF-8 on Windows) and converted to text only for display.

### catalog.db

```sql
CREATE TABLE device (
  id            INTEGER PRIMARY KEY,
  stable_key    TEXT    NOT NULL UNIQUE,  -- filesystem UUID or volume GUID, else derived
  label         TEXT,
  class         INTEGER NOT NULL CHECK (class BETWEEN 0 AND 6), -- internal, external, removable, network, cloud, virtual, optical
  fs_type       TEXT    NOT NULL,
  mount_path    BLOB    NOT NULL,
  capabilities  INTEGER NOT NULL,         -- bits: hard links, clones, ignores case, normalizes names, read-only, spinning disk
  total_bytes   INTEGER,
  free_bytes    INTEGER,
  first_seen_ms INTEGER NOT NULL,
  last_seen_ms  INTEGER NOT NULL
) STRICT;

CREATE TABLE scan (
  id           INTEGER PRIMARY KEY,
  started_ms   INTEGER NOT NULL,
  finished_ms  INTEGER,
  state        INTEGER NOT NULL CHECK (state BETWEEN 0 AND 4), -- listing, analyzing, complete, interrupted, failed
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

-- One row per distinct file content, however many files share it.
CREATE TABLE content (
  id               INTEGER PRIMARY KEY,
  sha256           BLOB    NOT NULL CHECK (length(sha256) = 32),
  sha256_key       INTEGER NOT NULL,      -- first 8 bytes; a much smaller index than the full hash
  size             INTEGER NOT NULL CHECK (size >= 0),
  header           BLOB    NOT NULL CHECK (length(header) <= 16),
  entropy_milli    INTEGER NOT NULL CHECK (entropy_milli BETWEEN 0 AND 8000), -- bits per byte x 1000
  sample_permille  INTEGER,               -- compressed size of samples, per 1000
  sniffed_mime_id  INTEGER REFERENCES mime(id),
  raw_hash         BLOB,                  -- TLSH
  raw_hash_status  INTEGER NOT NULL,      -- ok, first 16 MB only, too small, too uniform, skipped
  type_hash_status INTEGER NOT NULL DEFAULT 0, -- not needed, pending, done, ffmpeg missing, too large, unsupported, failed
  analysis_version INTEGER NOT NULL,
  media_json       TEXT CHECK (media_json IS NULL OR json_valid(media_json)) -- EXIF date, camera, duration, title
) STRICT;

CREATE INDEX content_key ON content(sha256_key);
CREATE INDEX content_type_hash_open ON content(id) WHERE type_hash_status IN (1, 3); -- redone once ffmpeg is installed
CREATE TRIGGER content_unique BEFORE INSERT ON content
WHEN EXISTS (SELECT 1 FROM content WHERE sha256_key = NEW.sha256_key AND sha256 = NEW.sha256)
BEGIN SELECT RAISE(ABORT, 'duplicate content'); END;

-- Type-specific similarity hashes. "part" allows several per file, such as video frames.
CREATE TABLE similarity (
  content_id   INTEGER NOT NULL REFERENCES content(id) ON DELETE CASCADE,
  algorithm    INTEGER NOT NULL,          -- PDQ, Chromaprint, MinHash, video frames
  part         INTEGER NOT NULL DEFAULT 0,
  algo_version INTEGER NOT NULL,
  quality      INTEGER,
  hash         BLOB    NOT NULL,
  PRIMARY KEY (content_id, algorithm, part)
) STRICT, WITHOUT ROWID;

-- What was found when looking inside an archive. Identical archives share one row.
CREATE TABLE archive (
  content_id     INTEGER PRIMARY KEY REFERENCES content(id) ON DELETE CASCADE,
  format         INTEGER NOT NULL,
  encryption     INTEGER NOT NULL,        -- none, contents, names and contents
  status         INTEGER NOT NULL,        -- complete, skipped, locked, limit reached, damaged, unsupported
  member_count   INTEGER,
  expanded_bytes INTEGER
) STRICT;

CREATE TABLE directory (
  id              INTEGER PRIMARY KEY,
  device_id       INTEGER REFERENCES device(id),
  archive_id      INTEGER REFERENCES archive(content_id) ON DELETE CASCADE, -- set for folders inside an archive
  parent_id       INTEGER REFERENCES directory(id) ON DELETE CASCADE,
  name            BLOB    NOT NULL,       -- full path for a root, otherwise one name
  file_id         BLOB,
  mtime_ns        INTEGER,
  origin          INTEGER NOT NULL,       -- user, application, system, unknown
  unit_kind       INTEGER NOT NULL DEFAULT 0, -- none, code repository, app bundle, library, web page
  listed_scan_id  INTEGER,                -- last scan that fully listed this folder; used to resume
  rollup_files    INTEGER,
  rollup_bytes    INTEGER,
  CHECK ((device_id IS NULL) <> (archive_id IS NULL))
) STRICT;
CREATE UNIQUE INDEX directory_child ON directory(parent_id, name) WHERE parent_id IS NOT NULL;
CREATE UNIQUE INDEX directory_root  ON directory(device_id, name) WHERE parent_id IS NULL AND device_id IS NOT NULL;
CREATE UNIQUE INDEX directory_archive_root ON directory(archive_id) WHERE parent_id IS NULL AND archive_id IS NOT NULL;

-- One row per file name on disk, or per archive member.
CREATE TABLE entry (
  id             INTEGER PRIMARY KEY,
  directory_id   INTEGER NOT NULL REFERENCES directory(id) ON DELETE CASCADE,
  name           BLOB    NOT NULL,
  kind           INTEGER NOT NULL,        -- file, symlink, other
  size           INTEGER NOT NULL CHECK (size >= 0),
  allocated      INTEGER,                 -- bytes really used on disk
  mtime_ns       INTEGER,
  ctime_ns       INTEGER,
  btime_ns       INTEGER,
  atime_ns       INTEGER,
  file_id        BLOB,                    -- inode or Windows file ID
  link_count     INTEGER,
  mode           INTEGER,
  owner_id       TEXT,
  group_id       TEXT,
  flags          INTEGER NOT NULL DEFAULT 0, -- hidden, read-only, sparse, online-only, encrypted, has extra streams
  content_id     INTEGER REFERENCES content(id),
  mime_id        INTEGER REFERENCES mime(id),
  class          INTEGER NOT NULL DEFAULT 0, -- unknown, asset, executable, config
  origin         INTEGER NOT NULL DEFAULT 0, -- unknown, user, application, system
  sensitivity    INTEGER NOT NULL DEFAULT 0, -- none, private key, credentials, locked archive, marked by user
  analysis_state INTEGER NOT NULL DEFAULT 0, -- pending, done, skipped, failed
  presence       INTEGER NOT NULL DEFAULT 0, -- present, missing
  seen_scan_id   INTEGER NOT NULL,
  extra_json     TEXT CHECK (extra_json IS NULL OR json_valid(extra_json)), -- symlink target, attribute names, owner names
  UNIQUE (directory_id, name)
) STRICT;
CREATE INDEX entry_content ON entry(content_id) WHERE content_id IS NOT NULL;
CREATE INDEX entry_size    ON entry(size);
CREATE INDEX entry_mime    ON entry(mime_id, size);
CREATE INDEX entry_linked  ON entry(file_id) WHERE link_count > 1;
CREATE INDEX entry_pending ON entry(id) WHERE analysis_state = 0;

-- Confirmed near-duplicates, kept so reopening a review is instant.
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
  code    INTEGER NOT NULL,               -- not permitted, vanished, changed while reading, timed out, ...
  message TEXT    NOT NULL,
  at_ms   INTEGER NOT NULL
) STRICT;

CREATE TABLE watch_state (
  device_id    INTEGER NOT NULL REFERENCES device(id) ON DELETE CASCADE,
  root         BLOB    NOT NULL,
  backend      INTEGER NOT NULL,
  coverage     INTEGER NOT NULL,          -- live, periodic rescan only, not permitted
  cursor       BLOB,                      -- FSEvents ID or USN position
  last_full_ms INTEGER,
  PRIMARY KEY (device_id, root)
) STRICT, WITHOUT ROWID;
```

### journal.db

Paths here are complete, and never refer to catalog row numbers, so recovery and undo work without the catalog.

- **`operation`** has one row for every run of any command, including read-only ones such as catalog and stats.
- **`file_change`** has one row for every file or folder a plan touches, with its old state, new state and undo status.

`history` and `undo` read these two tables.

```sql
CREATE TABLE volume (
  id         INTEGER PRIMARY KEY,
  stable_key TEXT NOT NULL UNIQUE,        -- same key as device.stable_key in the catalog
  label      TEXT
) STRICT;

CREATE TABLE plan (
  id           BLOB    PRIMARY KEY CHECK (length(id) = 16),
  kind         INTEGER NOT NULL,          -- deduplicate, organize, consolidate, patch restore, undo
  state        INTEGER NOT NULL,          -- draft, ready, committing, paused, needs attention, committed, abandoned
  revision     INTEGER NOT NULL,          -- goes up on every edit
  created_ms   INTEGER NOT NULL,
  cataloged_ms INTEGER NOT NULL,          -- age of the catalog it was built from
  config_json  TEXT    NOT NULL CHECK (json_valid(config_json)),
  app_version  TEXT    NOT NULL
) STRICT;

-- One row per run of any command.
CREATE TABLE operation (
  id             INTEGER PRIMARY KEY,     -- the number shown in history
  command        INTEGER NOT NULL,        -- catalog, stats, find, organize, commit, undo, config change, ffmpeg install, ...
  source         INTEGER NOT NULL,        -- TUI, CLI, MCP
  mcp_access     INTEGER,                 -- access level, for MCP only
  parent_id      INTEGER REFERENCES operation(id) ON DELETE SET NULL, -- e.g. the catalog refresh an organize run started
  resumes_id     INTEGER REFERENCES operation(id) ON DELETE SET NULL, -- the interrupted run this one continues
  undoes_id      INTEGER REFERENCES operation(id) ON DELETE SET NULL,
  plan_id        BLOB    REFERENCES plan(id) ON DELETE SET NULL,
  settings_json  TEXT    NOT NULL CHECK (json_valid(settings_json)), -- everything used, with secrets removed
  status         INTEGER NOT NULL,        -- running, finished, finished with skips, cancelled, interrupted, failed
  process_id     INTEGER NOT NULL,
  process_start_ms INTEGER NOT NULL,      -- with process_id, tells a crashed run from a live one
  started_ms     INTEGER NOT NULL,
  updated_ms     INTEGER NOT NULL,
  finished_ms    INTEGER,
  active_ms      INTEGER,                 -- time spent working, without pauses
  files_seen     INTEGER NOT NULL DEFAULT 0,
  files_changed  INTEGER NOT NULL DEFAULT 0,
  files_skipped  INTEGER NOT NULL DEFAULT 0,
  files_failed   INTEGER NOT NULL DEFAULT 0,
  bytes_read     INTEGER NOT NULL DEFAULT 0,
  bytes_changed  INTEGER NOT NULL DEFAULT 0,
  bytes_freed    INTEGER NOT NULL DEFAULT 0,
  result_json    TEXT CHECK (result_json IS NULL OR json_valid(result_json)), -- command-specific totals
  previous_json  TEXT CHECK (previous_json IS NULL OR json_valid(previous_json)), -- old settings, so a config change can be undone
  error_code     INTEGER,
  error_message  TEXT,
  details_removed_ms INTEGER,             -- set once old per-file rows are pruned
  app_version    TEXT    NOT NULL
) STRICT;
CREATE INDEX operation_recent  ON operation(started_ms);
CREATE INDEX operation_plan    ON operation(plan_id) WHERE plan_id IS NOT NULL;
CREATE INDEX operation_parent  ON operation(parent_id) WHERE parent_id IS NOT NULL;
CREATE INDEX operation_resumes ON operation(resumes_id) WHERE resumes_id IS NOT NULL;
CREATE INDEX operation_undoes  ON operation(undoes_id) WHERE undoes_id IS NOT NULL;
CREATE INDEX operation_running ON operation(id) WHERE status = 0;

CREATE TABLE plan_group (                 -- one duplicate set, or one destination folder
  id           INTEGER PRIMARY KEY,
  plan_id      BLOB    NOT NULL REFERENCES plan(id) ON DELETE CASCADE,
  title        TEXT    NOT NULL,
  reason       TEXT    NOT NULL,          -- message code and values, translated when shown
  suggested_by INTEGER NOT NULL,          -- rule, heuristic, LLM, decision model, user
  confidence   INTEGER                    -- per 1000
) STRICT;
CREATE INDEX plan_group_plan ON plan_group(plan_id);

-- One row per file or folder changed by a plan.
CREATE TABLE file_change (
  id             INTEGER PRIMARY KEY,
  plan_id        BLOB    NOT NULL REFERENCES plan(id) ON DELETE CASCADE,
  operation_id   INTEGER REFERENCES operation(id) ON DELETE SET NULL, -- the run that carried it out; empty while planned
  group_id       INTEGER REFERENCES plan_group(id),
  sequence       INTEGER NOT NULL,
  depends_on     INTEGER,                 -- another file_change; plain IDs here and in undone_by keep cleanup fast
  kind           INTEGER NOT NULL,        -- see section 6
  approval       INTEGER NOT NULL DEFAULT 0, -- waiting, approved, rejected, out of date
  state          INTEGER NOT NULL DEFAULT 0, -- planned, started, done, skipped, failed, needs attention

  -- old state, saved before the change
  old_volume_id  INTEGER REFERENCES volume(id),
  old_path       BLOB,
  old_file_id    BLOB,
  old_size       INTEGER,
  old_mtime_ns   INTEGER,
  old_sha256     BLOB CHECK (old_sha256 IS NULL OR length(old_sha256) = 32),
  old_meta_json  TEXT CHECK (old_meta_json IS NULL OR json_valid(old_meta_json)), -- permissions, owner, times, attribute names

  -- new state, saved after it
  new_volume_id  INTEGER REFERENCES volume(id),
  new_path       BLOB,
  new_file_id    BLOB,
  new_size       INTEGER,
  new_mtime_ns   INTEGER,
  new_sha256     BLOB CHECK (new_sha256 IS NULL OR length(new_sha256) = 32),
  trash_path     BLOB,
  keeper_path    BLOB,                    -- the copy that was kept, for duplicates and patches
  clash_style    INTEGER,                 -- set only if the file was renamed to avoid a clash

  -- short keys that keep lookups fast without indexing whole paths
  old_path_key   INTEGER,
  new_path_key   INTEGER,
  file_key       INTEGER,                 -- from volume and file ID; finds later changes to the same file

  undo_state     INTEGER NOT NULL DEFAULT 0, -- not carried out, can undo, undone, conflict, can't undo
  undo_reason    INTEGER,                 -- trash emptied, no copy left, edited since, ...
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
CREATE INDEX file_change_open      ON file_change(plan_id) WHERE state IN (1, 5); -- crash recovery looks only here
CREATE INDEX file_change_old_path  ON file_change(old_path_key);
CREATE INDEX file_change_new_path  ON file_change(new_path_key);
CREATE INDEX file_change_file      ON file_change(file_key);

CREATE TABLE approval (
  id          INTEGER PRIMARY KEY,
  plan_id     BLOB    NOT NULL REFERENCES plan(id) ON DELETE CASCADE,
  revision    INTEGER NOT NULL,
  plan_digest BLOB    NOT NULL CHECK (length(plan_digest) = 32), -- hash of exactly what was approved
  channel     INTEGER NOT NULL,           -- TUI, CLI, MCP confirmation, MCP full access
  given_ms    INTEGER NOT NULL,
  used_ms     INTEGER
) STRICT;

CREATE TABLE stage (                      -- hidden staging folders, so none is ever forgotten
  plan_id    BLOB    NOT NULL REFERENCES plan(id),
  volume_id  INTEGER NOT NULL REFERENCES volume(id),
  path       BLOB    NOT NULL,
  removed_ms INTEGER,
  PRIMARY KEY (plan_id, path)
) STRICT, WITHOUT ROWID;

CREATE TABLE patch (                      -- warns before a keeper is removed; patches also work without it
  id              INTEGER PRIMARY KEY,
  patch_path      BLOB    NOT NULL UNIQUE,
  keeper_path     BLOB    NOT NULL,
  keeper_sha256   BLOB    NOT NULL,
  original_sha256 BLOB    NOT NULL,
  keeper_clone    BLOB,                   -- protected clone, if the filesystem allows one
  verified_ms     INTEGER NOT NULL
) STRICT;
CREATE INDEX patch_keeper ON patch(keeper_sha256);

CREATE TABLE wizard (                     -- unfinished wizards, for resume
  id           INTEGER PRIMARY KEY,
  command      INTEGER NOT NULL,
  step         INTEGER NOT NULL,
  answers_json TEXT    NOT NULL CHECK (json_valid(answers_json)),
  updated_ms   INTEGER NOT NULL
) STRICT;
```

**What counts as one operation**

- Building a plan and committing it are two operations on the same plan. History shows them together.
- Each MCP tool call is one operation. Asking for the next page or a job's progress isn't.
- A live catalog session is one operation, with running totals.
- `--help`, `--version` and shell completions aren't recorded.

**When it is written**

- The row is saved as "running" before work starts, then updated at most every 5 seconds, and once at the end.
- At startup, a "running" row whose process is gone becomes "interrupted".
- If the row can't be saved, a changing command refuses to start. A read-only one continues with a warning.

**Speed, measured with one million rows in these exact tables:**

| Step | Result |
|---|---|
| Record the start and end of an operation | 0.06 ms |
| Save planned file changes, 20,000 per transaction | 72,000 per second |
| Save "started" and "done" for a batch of 256 | 1.6 ms per batch |
| Space used | About 460 bytes per change |
| Remove old rows | 39,000 per second |

Disk flushes were fast on this VM. A real disk may need 10 ms or more per batch, still small next to moving 256 files.

**Retention**

| Record | Kept |
|---|---|
| Read-only operations | 90 days, at most 10,000 |
| Changing operations, one row each | Forever |
| Their file changes | One year, at most 2 GB (about 4.5 million), oldest removed first |
| Unfinished work and the latest 10 changing operations | Always, even above the limit |

Cleanup removes 5,000 rows at a time, only while dataman is idle. A cleaned operation stays in the history, marked "details removed, can't be undone". All limits are settings.

**Catalog speed at 10 million files,** measured with a simplified version of its tables: about 82,000 rows written per second, a 2.3 GB database, all duplicate groups found in 0.8 s, and totals by type in 0.8 s.

### JSON config

Every file has a `schema_version` and a published JSON Schema.

- **Saving** writes a temp file, flushes it, then replaces the old one. The previous version stays as `.bak`.
- **A mistake** is reported with its exact location, and the file is never silently reset.
- **A file from a newer dataman** is opened read-only.

`config.json`:

```json
{
  "schema_version": 1,
  "catalog": {
    "exclude_device_classes": ["network", "cloud"],
    "exclude_globs": [],
    "recurse_archives": "user_content",
    "archive_limits": { "max_depth": 4, "max_expanded_bytes": 10737418240, "max_ratio": 200, "max_members": 1000000 },
    "memory_limit_bytes": 268435456,
    "stuck_read_seconds": 300,
    "stale_after_hours": 24
  },
  "plan": { "watch_folders": true },
  "live": { "scope": "whole_system", "full_sweep_hours": 24 },
  "dedupe": { "raw_distance": 30, "image_distance": 31, "text_overlap": 0.8 },
  "patch": { "min_saving_ratio": 0.5, "min_saving_bytes": 4096, "location": "beside" },
  "organize": {
    "clash_style": "number",
    "units": { "always": [], "never": [] }
  },
  "removal": { "default": "trash" },
  "history": { "detail_days": 365, "detail_max_bytes": 2147483648, "read_only_days": 90, "read_only_max_rows": 10000 },
  "logs": { "level": "info", "max_days": 30, "max_total_bytes": 209715200 },
  "secrets": { "auto_lock_minutes": 15 },
  "ffmpeg": { "path": null, "suggest": true },
  "ui": { "language": "auto", "theme": "auto", "mouse": true, "reduced_motion": false }
}
```

`schemes/personal.json`. Folders form a tree; the first matching rule wins:

```json
{
  "schema_version": 1,
  "name": "Personal",
  "folders": [
    {
      "name": "Finance",
      "description": "Money, tax and investment records",
      "folders": [
        {
          "name": "Taxes",
          "description": "Tax returns and supporting forms",
          "rules": [
            { "all": [ { "extension": ["pdf"] }, { "name_matches": "(?i)(tax|1099|w-?2)" } ] }
          ]
        }
      ]
    },
    {
      "name": "Photos",
      "description": "Pictures taken with a camera or phone",
      "rules": [ { "all": [ { "mime": "image/*" }, { "has_metadata": "camera" } ] } ],
      "subfolder_pattern": "{taken:%Y}/{taken:%m}"
    }
  ],
  "unmatched": "leave_in_place"
}
```

`providers.json`. The three kinds are `openai_chat`, `system_one` and `openai_decisions`:

```json
{
  "schema_version": 1,
  "providers": [
    {
      "id": "local-decisions",
      "kind": "system_one",
      "base_url": "http://localhost:11434",
      "model": "nimble",
      "api_key_ref": null,
      "min_confidence": 0.8
    }
  ]
}
```

`secrets.json`. Everything readable here is safe to see; labels and passwords are inside `data`:

```json
{
  "schema_version": 1,
  "kdf": { "algorithm": "argon2id", "memory_kib": 262144, "passes": 3, "lanes": 4, "salt": "<base64>" },
  "wrapped_key": { "nonce": "<base64>", "data": "<base64>" },
  "entries": [
    { "id": "7f3a91c2", "kind": "archive_password", "nonce": "<base64>", "data": "<base64>" }
  ]
}
```

`profiles/consolidate/monthly-cleanup.json`:

```json
{
  "schema_version": 1,
  "roots": ["~/Downloads", "~/Documents"],
  "refresh_catalog": true,
  "remove": { "rules": ["empty_files", "unfinished_downloads"] },
  "deduplicate": { "exact": true, "near": ["image", "text"], "prefer_keepers_in": ["~/Documents"] },
  "organize": { "scheme": "personal", "provider": "local-decisions", "into": "~/Documents", "clash_style": "date" },
  "removal": "trash"
}
```

Paths that aren't valid Unicode are saved as `{ "bytes": "<base64>" }`, so none is lost.

## 6. How changes are made

Deduplicate, organize, consolidate, patch restore and undo all use this one engine.

```text
refresh catalog -> build plan -> review -> approve -> commit -> report -> undo (if possible)
                      ^            |
                      +--- edit ---+
```

1. **Refresh.** The chosen folders are re-cataloged; unchanged files are not read again. You can use the existing catalog instead, with a warning if it is old.
2. **Build.** Suggestions become file changes, grouped by duplicate set or destination, each with a reason.
3. **Approve** everything, a group, or one change. The approval stores a hash of the exact plan, so any later edit cancels it.
4. **Commit** in batches of up to 256 changes:
   1. Check that each file is still what was planned: identity, size, times, and hash if anything looks different. Skip and report it if not.
   2. Save its old state and "started" to `journal.db` and flush to disk.
   3. Make the changes, never overwriting an existing file.
   4. Flush the affected folders.
   5. Save the new state and "done".
5. **Pause** any time with one key. The current batch finishes first.

### Watching while a plan is open

By default, dataman watches the folders a plan touches from just before the refresh until the commit ends. It uses ordinary folder watching, without admin rights.

- **Something outside changes a file in the plan:** the file is cataloged again and its plan item is marked "out of date". It is held back, along with anything that depends on it, such as removing copies of a changed keeper. You approve the updated item again; the rest of your approval stands.
- **New files** in those folders are listed as "not in this plan" and left alone.
- **dataman's own changes are ignored.** An event counts as its own only if it matches a change recorded as started and the file ends up in the recorded new state.
- **Lost events, or a folder that can't be watched** (some network drives, or the Linux watch limit): the screen says so, and dataman relies on the check in step 4.
- **If dataman is closed between plan and commit,** nothing is watching. The commit starts watching again, then compares the plan's files with the disk before the first batch.

Watching catches changes early; it never replaces the check in step 4. Turn it off with `plan.watch_folders` or `--no-watch`.

### Changes and recovery

After a crash, dataman checks the disk for every change marked "started". It trusts what it finds, not what it expected.

| Change | If interrupted |
|---|---|
| Create folder | Exists: done. Missing: retry |
| Add hard link | New name is the same file: done. Missing: retry |
| Rename a file or a whole unit | Only the new name exists with the expected identity: done. Only the old: retry |
| Remove old name | Allowed only while the new name is confirmed as the same file |
| Copy to another volume | Discard the partial temp copy and restart. The original goes only after the copy's hash matches |
| Move to trash | Old name still there: retry. Gone: find it in the trash and record where |
| Delete permanently | Old name still there: check again, then delete |
| Write patch | Discard the partial file. The original goes only after a test restore matches its hash |
| Remove empty folder | Only if still empty |

**Anything that fits no row stops as "needs attention"** and shows both paths. dataman never guesses. An unfinished plan is offered for resume at the next start.

### Safety rules

1. No change without an approval that matches the exact plan.
2. Never overwrite an existing file.
3. Never remove a duplicate unless its keeper was just confirmed on disk. For permanent deletion, both are hashed again first.
4. "Delete all copies" needs a typed confirmation.
5. System files are never changed. Application files need the user to turn that on.
6. Files on another device, or reached twice through links, are compared by device and file identity, not by path.
7. Sensitive files are never suggested for removal or patching, never previewed, and never sent to a model.
8. A file with dependent patches can't be removed until those patches are restored or dropped.
9. Organize changes a file's name only when there was a real clash, and records the old name.
10. The data folder, staging folders and `.dataman` folders are excluded from every operation.
11. If the disk fills up or a device disappears, the commit pauses. Free space is checked before it starts.

## 7. History and undo

`dataman history` lists operations, newest first. Opening one shows its settings, totals, errors and every file change. `dataman history undo` reverses a whole command, one group (a duplicate set or destination folder), or single files.

**Undo is a plan like any other:** you see what will happen, approve it, and it is journaled and can be resumed. It gets its own history entry, so an undo can itself be undone.

### What can be undone

| Change | Undo |
|---|---|
| Rename, move, organize | Move back to the old path and name; recreate missing folders |
| Move to another drive | Copy back, verify, then remove the copy |
| Move to trash | Take it out of the trash |
| Permanent deletion of a duplicate | Copy the surviving identical file and restore name, dates and permissions. Lost extras, such as macOS tags, are listed |
| Replaced by a patch | Rebuild from the patch and keeper, checked by hash |
| Removed empty folder | Create it again |
| Settings or scheme change | Put the previous version back |
| Permanent deletion with no identical copy left | **Not possible** |
| Trash emptied since | Same as permanent deletion |
| Catalog refresh, stats, search | Nothing to undo |
| Saved passwords, ffmpeg install | Not through undo; use `secrets` and `ffmpeg` |

dataman never empties the trash, but some systems do it on their own schedule.

### When things changed since

Each file is checked first and shown as ready, needing a choice, or not possible. The rest can always go ahead.

| Situation | What dataman offers |
|---|---|
| File edited since it was moved | Move it back with the edits; its contents are never changed |
| File moved or renamed outside dataman | Find it by file identity, then by hash, and offer to move it from there |
| Something else now sits at the old path | Never overwrite: skip, or restore beside it under a clash-style name |
| Drive not connected | Leave those files for later; they stay undoable |
| Keeper edited, so the patch can't restore | Use a saved clone or another identical file, else not possible |
| A later operation changed the same file | Undo the later change first. It is added to the plan and clearly marked, or you skip the file |
| The new folder has gained other files | Keep the folder and those files |

**Partial undo** changes only what you picked plus what it depends on. A command can therefore be partly undone, and history shows how much: "Organize, 1,204 files, 37 undone".

I ran these rules through 100,000 random histories with outside changes. No content was lost, nothing was overwritten, and every file reported as undone was back at its original path. PR 11 repeats this on real files.

```text
+ History > Operation 42 -------------------------- Organize, 1,204 files +
| When: 12 Mar 2027 14:02, TUI, 38 s    Undone: 37 of 1,204               |
|                                                                         |
| > [x] Finance/Taxes          212   ready                                |
|   [x] Photos/2024/06         640   ready                                |
|   [-] Music                  300   2 need a choice                      |
|   [ ] Documents               52   1 not possible: trash was emptied    |
|                                                                         |
| Space select   Enter open files   U preview undo   ? help               |
+-------------------------------------------------------------------------+
```

## 8. Commands

Each command is a wizard in the TUI and a set of flags in the CLI. Wizard answers are saved at every step.

### Catalog

**Wizard:** folders → devices (with classes to exclude) → what to analyze → archives and encrypted files → system and app content → live mode → summary → run.

**Two stages.** The first lists names and metadata, so results are browsable quickly. The second reads contents, once per file (section 4). After the first stage the total is known, so the time estimate is realistic; until then the screen shows a count, not a guess.

- **Unchanged files are skipped,** judged by identity, size and times.
- **Resume:** a finished folder is marked with the scan's number, so a restart continues with the rest.
- **Origin** comes from OS locations, package databases, app folders, game libraries and bundle markers. Config files are always kept in scope.
- **Sensitive files** are found by name and header: private keys, credential files, password databases, locked archives.
- **Read-only:** nothing is written outside the data folder. Some systems may still update a file's "last accessed" time.

**Archives.** User content only, by default. dataman reads in memory first, then mounts read-only if the OS allows it without admin rights, then uses a private temp folder. Limits apply to size, ratio, count and depth. An encrypted archive asks: save password, use once, use for all remaining in this run, or skip. Questions queue up, so the scan never stops for one. DMG files open only on macOS.

### Live catalog

Covers the whole system by default and runs until stopped. Changes are grouped for a moment before being cataloged. Lost events trigger a rescan of the affected folder, and a full sweep runs on a schedule. "Whole system" means everything your account may read: folders only an administrator can read are counted and shown as not covered.

| OS | What it needs | If you decline |
|---|---|---|
| Linux | Admin rights once, through `pkexec` or `sudo`. A tiny helper opens the kernel's event stream, hands it to dataman and exits within moments | Watches folders one by one up to the system limit; rescans the rest on a schedule |
| macOS | No admin rights. **Full Disk Access**, which you grant by hand to your *terminal app*, then restart it. dataman opens the right settings page | Works without Mail, Messages and other protected folders, and lists them |
| Windows | No admin rights for live events | Nothing changes; admin rights would only speed up catching up after a restart |

- **The Linux helper** never reads files or config and runs before anything else in dataman loads. I tested this handover: the normal process received events for the whole filesystem with no privileges of its own. Events from folders you can't read are discarded.
- **Drives connected later** on Linux need another prompt, or use ordinary watching.
- dataman warns if it is itself run as an administrator.

### Deduplicate

**Wizard:** folders → exact only, or near-duplicates too → which types → keeper preferences → trash or delete → review → approve → commit.

**Keeper suggestion**, in order: inside a project folder or bundle; outside Downloads, Desktop and temp folders; better quality for near-duplicates; no "copy" or "(1)" in the name; oldest.

| Set | Default suggestion |
|---|---|
| Exact copies, user files | Keep one, trash the rest |
| Exact copies inside project folders, bundles or apps | Keep all |
| Near-identical text or documents | Patch, if it saves enough |
| Similar photos, audio, video | Show side by side, suggest nothing; patch offered if it saves enough |
| Keys, credentials, encrypted files | Keep all |
| Empty files | Listed separately, never treated as duplicates |

For each set you can keep one, keep several, keep all, delete all, or keep one and patch others.

**Near-duplicates** need two agreeing signals: the type-specific hash plus dimensions, duration or raw similarity. Sets are built around one keeper, so A≈B and B≈C never quietly makes A≈C.

```text
+ Deduplicate > Review ------------------------------ 212 sets, 48.3 GB +
| Sets                       | Set 14 of 212   exact copies   3 x 24 MB |
|  [x] IMG_2041.jpeg   3     | KEEP   ~/Photos/2024/IMG_2041.jpeg       |
|  [x] budget.xlsx     2     | TRASH  ~/Downloads/IMG_2041.jpeg         |
|> [ ] beach.png       2     | TRASH  ~/Desktop/IMG_2041 (1).jpeg       |
|  [ ] notes.md        4     |                                          |
|                            | Why: the kept copy is in Photos and is   |
|                            | the oldest. All three are identical.     |
+----------------------------+------------------------------------------+
| Approved 2 of 212, frees 71 MB once the trash is emptied              |
| Space approve  K keep  P patch  D diff  A approve all  C commit  ? help|
+------------------------------------------------------------------------+
```

### Patches

A `.patch` file holds a readable header plus the difference: the original's name, size, hash, times, permissions and attributes, and the keeper's hash and relative path. It can be restored without the database.

- **Location:** beside the keeper, or in a `.dataman` folder in the same directory.
- **Making one:** a quick overlap check rules out hopeless pairs. The rest are built, test-restored and compared by hash before the original is touched.
- **Threshold:** saves at least 50% and at least 4 KB. Large files use zstd to limit memory.
- **Keeper protection:** where the filesystem can clone files (APFS, btrfs, XFS, ReFS), a clone of the keeper is stored beside the patch and takes almost no space.
- **Without clones,** each such patch shows: "If you edit or delete the kept file, this one can't be restored." The review screen, history and `dataman patch verify` repeat it.

### Organize

**Wizard:** folders → scheme (OS-style, by topic, saved, new, or suggested by an LLM) → matching (rules, LLM or decision model) → clash style → where results go → preview tree → review uncertain files → approve → commit.

**Matching order:** your rules, then built-in rules, then the model for what is left. Low-confidence files go to review and otherwise stay put.

**Name clashes.** You pick one style, with a live preview of real clashes:

| Style | Example |
|---|---|
| Ascending number (default) | `report (2).pdf` |
| Date | `report 2024-03-17.pdf` |
| Month | `report 2024-03.pdf` |
| Date and time | `report 2024-03-17 14.05.09.pdf` |
| Original folder | `report (Invoices).pdf` |
| Short content code | `report a1b2c3d4.pdf` |
| No rename | Keeps the name, in a subfolder named after the old folder |

- **A real clash** follows the destination's own rules, such as whether `Report.pdf` and `report.pdf` are the same name there.
- **Who keeps the plain name:** a file already there; otherwise the oldest, then alphabetical order of the full path. The result is always the same for the same files.
- **Still clashing?** The next free number is added: `report 2024-03 (2).pdf`.
- Dates use the date taken, else the modified date. Endings such as `.tar.gz` stay whole, long names are shortened to fit, and companion files get the same new name.
- **A clash that appears during commit** is held back with a suggested name for you to approve.
- A name the destination doesn't allow isn't a clash; the file stays put and is reported.
- **Identical files with the same name:** organize keeps both and points you to deduplicate.

**Project folders move as one unit.** dataman shows why it chose each one.

| Sign | Treated as a unit |
|---|---|
| `.git`, `.hg`, `.svn`, `.jj` | Always |
| App bundles; Photos, Music, Final Cut, Logic and Lightroom libraries; virtual machines | Always |
| `Cargo.toml`, `package.json`, `pyproject.toml`, `go.mod`, `pom.xml`, Gradle, `.sln`, `CMakeLists.txt`, Xcode, Unity, Unreal or Godot projects, Obsidian vaults | Always |
| DVD and Blu-ray folders, saved web pages, multi-part archives | Always |
| `Makefile`, `.idea`, `.vscode` | Only with a second sign |

- **Nested projects:** the outermost one wins, so submodules, workspaces and `node_modules` travel with it. `~/code` holding three repositories is three units, not one.
- **Never a unit:** your home folder, Desktop, Documents, drive roots, or a folder you picked, even if it contains a stray `.git`.
- **Picked a folder inside a project?** dataman warns and leaves it alone by default.
- **Warned about first:** Git worktrees, Python virtual environments and Lightroom catalogs, which store full paths and may need repair after a move.
- `organize.units` in the config overrides any of this.

Companion files such as `.xmp` sidecars, subtitles and Live Photo pairs follow their main file.

**Commit on a volume with hard links:**

1. Create a hidden staging folder on the same volume.
2. Build the new structure there with hard links.
3. Check that every link is the same file as its original, and that the counts match.
4. Move the finished folders into place, merging into existing ones without overwriting.
5. Remove old names, each only after its new name is confirmed.
6. Remove folders that are now empty, then the staging folder.

Each file has at least one valid name throughout. Whole units are renamed in step 4, since folders can't be hard-linked. Synced cloud folders use rename, because hard links can trigger duplicate uploads. Online-only files may move within their synced folder but never out of it. Before approval, dataman lists symlinks that the move would break.

### LLMs and decision models

Optional: everything works without a server.

- **Decision models** answer "which folder?" with a probability for each option. dataman walks the scheme one level at a time, sends each folder's description, and always offers "none of these". It supports System One (Ollama, llama.cpp, vLLM, TypeSafe) and OpenAI Decisions.
- **LLMs** get the same question with a JSON schema, and every answer is checked locally. They can also draft a scheme from names and paths, which you edit before use.
- **Confidence isn't proof.** In my test a small model was fully confident about a wrong answer. Model choices are always marked as such in review.
- **Privacy:** only names, paths, types, sizes, dates and media tags are sent. A server that isn't on this computer needs a one-time confirmation showing a sample of what will be sent.
- **File names are untrusted.** A model can only pick from the offered folders, so a file name containing instructions can't cause anything else.

### Consolidate

One wizard, one plan, one approval. Order: remove, then deduplicate, then organize what remains. Removal rules are suggestions you turn on: empty files, OS leftovers, unfinished downloads, old installers. The setup is saved as a profile and can be run again.

### Stats

Counts, sizes and space really used; breakdown by type, class, origin and device; largest files and folders; duplicate and near-duplicate savings; estimated compression savings, labelled as an estimate; coverage and errors.

### Video and ffmpeg

Without ffmpeg, videos are compared byte by byte and marked, so they are analyzed properly once it arrives. dataman looks for your chosen path, then its own copy, then the system's.

**On first run, if ffmpeg is missing,** dataman asks once: install it now, open the [download page](https://www.ffmpeg.org/download.html), or not now. The screen also shows `brew`, `winget` or `apt` commands, and the download's source, size and licence.

**Installing it** needs no admin rights:

1. Download the pinned file into `tmp/`. An interrupted download resumes.
2. Check its SHA-256 against the value built into dataman. A mismatch deletes it.
3. Unpack only `ffmpeg` and `ffprobe` into `tools/ffmpeg/<version>/`, in one final rename.
4. Run `ffmpeg -version`. If it fails, remove it and show the manual link.

| | Detail |
|---|---|
| Source | [Jellyfin's portable build](https://github.com/jellyfin/jellyfin-ffmpeg/releases/tag/v8.1.4-1) 8.1.4-1, for all six targets |
| Download | 31–66 MB; about 115–220 MB installed |
| Licence | GPL 3. dataman runs it as a separate program and doesn't ship it, so dataman stays MIT. The install screen links the licence and source |
| Offline or refused | Nothing changes; `dataman ffmpeg install` works later |
| Removed later | Noticed at the next start; back to byte-level matching, with an offer to reinstall |
| Updates | A new dataman release pins a newer version and offers it |
| Linux without glibc, such as Alpine | This build can't run there; dataman points to the system package |

ffmpeg runs with time and memory limits and may open only local files. MCP can't install it.

## 9. CLI

```text
dataman                                  open the TUI
dataman catalog [PATH]... [--exclude GLOB] [--exclude-class CLASS]
                [--archives off|user|all] [--metadata-only] [--live] [--resume]
dataman devices
dataman stats [PATH]... [--by mime|class|origin|device] [--top N]
dataman find [QUERY] [--mime M] [--larger SIZE] [--sensitive]
dataman deduplicate [PATH]... [--near] [--types image,text] [--remove trash|delete]
dataman organize [PATH]... --scheme NAME [--into DIR] [--provider ID] [--clash STYLE]
dataman consolidate [PATH]... [--profile NAME]
dataman plan list|show|edit|approve|commit|pause|resume|abandon [ID]
dataman history [--all] [--command NAME] [--path PATH] [--since DATE]
dataman history show ID [--files] [--failed]
dataman history undo ID [--group N]... [--file PATH]...
dataman history prune [--older-than DAYS]
dataman patch create|restore|verify|list
dataman scheme list|show|new|suggest|validate
dataman secrets list|remove|change-password|reset
dataman ffmpeg status|install|remove
dataman logs path|show|export
dataman config get|set|path|validate
dataman mcp [--access LEVEL] [--root PATH]...
dataman doctor                           check databases, permissions, ffmpeg and unfinished work
```

- **Changing commands, including undo, only create a plan.** `dataman plan commit ID` asks for confirmation. Scripts pass `--approve-digest DIGEST`, so they can approve only the exact plan they saw.
- **`history`** hides read-only operations unless you pass `--all`.
- **Existing catalog:** `--use-existing-catalog` skips the refresh.
- **Watching:** `--no-watch` turns off folder watching for that run, on any command that builds or commits a plan.
- **Passwords:** `--master-password-stdin` or `--master-password-file PATH`. Never a plain argument or environment variable.
- **Output:** `--json` everywhere, progress on stderr, `NO_COLOR` respected.
- **Exit codes:** 0 success, 1 error, 2 bad usage, 3 finished with some files skipped, 4 needs attention, 5 needs approval, 130 interrupted.

## 10. TUI and languages

- **Home:** Catalog, Deduplicate, Organize, Consolidate, Stats, History, plus unfinished work and catalog age.
- **Every screen** has key hints, `?` for help and `Esc` to go back. The mouse is optional.
- **Progress** shows files, bytes, speed, time left, current file, waiting devices and errors, with pause.
- **Design:** one accent colour; meaning never carried by colour alone; light, dark and 16-colour themes. Works from 80 by 24.
- **Previews:** images, text differences and file details side by side, for files under a size limit.
- **Hostile names:** control characters are escaped before display.
- **After a crash,** the terminal is restored and the next start offers to resume.

**Languages**

- **Choice:** `--lang`, then `ui.language` in the config, then the system language, then English. Regional variants such as Canadian French use French.
- **Translated:** the TUI and the CLI's readable output, including prompts, errors, plurals, numbers and dates.
- **Always English:** command names, `--help`, JSON output, exit codes, logs and MCP. clap has no built-in translation support yet.
- **Folder names** in built-in schemes are offered in your language when you create the scheme, then stay as saved.
- **Keys** are the same in every language. Yes and no also accept `o` and `s`.
- **Checks in CI:** a missing or extra text, a mismatched value name or a missing plural form fails. Screens are tested in all three languages, since French and Spanish run longer.
- **Adding a language** means adding one text file and its name. A native speaker should review the French and Spanish before v1.0.

## 11. MCP server

Runs locally over stdio. The access level is set at launch and each level includes the ones before it:

| `--access` | Adds | Tools |
|---|---|---|
| `stats` (default) | Totals only, no file names | `get_stats`, `list_devices` |
| `read` | Look at files, plans and history | `find_files`, `get_file`, `list_duplicates`, `list_schemes`, `get_plan`, `list_operations`, `get_operation`, `get_job` |
| `plan` | Refresh the catalog; build plans, including undo | `start_catalog`, `cancel_job`, `create_dedupe_plan`, `create_organize_plan`, `create_consolidate_plan`, `create_undo_plan`, `edit_plan`, `save_scheme` |
| `commit` | Carry out a plan after you confirm | `commit_plan` |
| `full` | Carry out a plan without asking | same tools |

- **Enforced twice.** Tools above the level aren't listed and are refused if called. The engine also checks the level itself. It can't be raised without restarting the server.
- **`commit`:** if the client can show a prompt, dataman shows counts, sizes and any permanent deletions. If it can't, you approve in the TUI or with `dataman plan approve`.
- **`full`** still plans, rechecks, journals and uses the trash. Permanent deletion, moves to another drive and "delete all copies" must be named explicitly in the call.
- **`--root PATH`** limits the server to certain folders. Without it, it sees the whole catalog except protected system files.
- **Passwords** are never accepted through MCP. Start the server with `--master-password-file` if it needs saved ones.
- **History:** every tool call is recorded with its access level.

**Risks at `full`:** file names are text written by others, and an agent may follow instructions hidden in one. Use it with `--root`. At any level, an agent that also has a shell could run dataman's CLI or relaunch the server at a higher level. The levels protect against mistakes, not a hostile agent.

## 12. Passwords and logs

### Master password

- **Protection:** the password goes through Argon2id (256 MB of memory, 0.7 s on my VM) to unlock a random key, which encrypts each entry with XChaCha20-Poly1305. Changing, swapping or damaging an entry is detected.
- **Unlock** is asked for when first needed. The key stays in memory for that session, locks after 15 idle minutes, and is wiped on exit.
- **Change:** everything is re-encrypted under a new key, including the `.bak` file. Older copies in your own backups still open with the old password.
- **Forgotten:** it can't be recovered. `dataman secrets reset` deletes the saved secrets after a typed confirmation; archives simply ask again, and nothing else is lost.
- **Without a prompt** (scripts, MCP): if no password is given, locked archives are marked as locked and the run continues with exit code 3.
- **Live catalog** asks at the start. If it locks, new protected archives wait in a queue.
- **Not hidden:** once you open a protected archive, its file names and hashes are stored unencrypted in the catalog. The wizard says so.

### Logs

- **Format:** one JSON line per event with time, level, operation number and file change number, in `logs/`. Each running dataman writes its own file, so two can't disturb each other.
- **Compressed:** a file is closed at 20 MB or at exit, then compressed with gzip in the background. The total stays under 200 MB and 30 days.
- **Never in the way:** log lines go through a bounded queue. If it overflows, lines are dropped and the number is logged.
- **After a crash:** the current file is plain text and flushed every second, so at most the last second is lost. A crash also writes a report file at once. Leftover files are compressed at the next start. File changes are always complete in `journal.db`.
- **Secrets** use a type that can't be printed or saved. A test plants a fake password and searches logs, databases, crash reports and MCP replies for it.
- **File paths are private.** Local logs include them, readable only by you. `dataman logs export` replaces each folder and file name with a code that is consistent within that export, removes the user and computer names, and shows you the result before saving.

## 13. Testing

| Layer | What it proves |
|---|---|
| Unit tests | Rules, heuristics, path handling, config and schema migrations |
| Property tests | Random file trees and plans: no content is ever lost, names change only for real clashes, undo restores the start state |
| Undo tests | Random histories, outside edits, emptied trash and partial undo, on real files |
| Watch tests | Files edited, moved, added or deleted at random during review and commit: affected items are held back and the rest still run. dataman never reacts to its own changes. With events dropped or watching off, the recheck still catches every changed file |
| Crash tests | dataman is killed before and after **every** journal write and file change, then resumed. The result must match an uninterrupted run. Undo included |
| **UI stall test** | The file layer hangs forever, the database is slow and the AI server never answers, while keys are pressed. Fails if any key takes over 100 ms to show on screen, or if quitting takes over 2 s |
| Power-loss tests | Linux CI, nightly, using `dm-flakey` on ext4, XFS and btrfs |
| Fault tests | Disk full, permission denied, device removed, file changed mid-run, damaged database |
| Fuzzing | Archive readers, patch reader, HEIC, config, path conversion, rules, file-type parsers, model replies |
| Screen tests | Snapshots of every screen at three sizes and in three languages |
| Read-count test | Counts reads per file, and fails if a file is read twice without a listed reason |
| Recording test | Every command, from every source, leaves exactly one finished `operation` row |
| ffmpeg install | Wrong checksum, cut-off download, offline, deleted afterwards |
| Real filesystems | APFS (both case modes), NTFS, exFAT, ext4, btrfs, XFS through disk images |
| Scale and speed | 10 million synthetic files: catalog, duplicates, stats, memory use, journal growth; benchmarks for each reader setting |

**The test that matters most:** after any crash at any point, every original file's contents still exist somewhere known. If it fails, the pull request doesn't merge.

File-type and archive parsers run with time and memory limits, and a parser failure marks that file as failed instead of ending the scan. Any crash found by fuzzing becomes a permanent test.

### Local AI server for development

dataman never needs this. It lets us test against a real server with one command:

```text
cargo xtask ai start      download once, check, start on a free local port
cargo xtask ai stop
```

- **One server does both jobs:** llama.cpp serves the LLM and decision-model APIs and loads each model on demand.
- **Pinned** by version and SHA-256 in `xtask/ai.lock.json`. Cached in the user's cache folder (`~/.cache/dataman-dev` on Linux), outside the repository.

| Part | Version | Download |
|---|---|---|
| llama.cpp | b13368, the build behind stable v1.2.0 | 15–27 MB; 24.5 MB on Linux x64 |
| LLM: Qwen3.5-0.8B, Q4_0 | Apache-2.0 | 563 MB |
| Decision model: Julia-1, Q8_0 | Apache-2.0 | 168 MB |

**Tried on my VM,** sorting 12 made-up files into 7 folders:

| Model | Correct | Time per file |
|---|---|---|
| Qwen3.5-0.8B | 11 of 12; 12 with fuller folder descriptions | 0.3 s |
| Qwen3-0.6B, 429 MB | 7 of 12 | 0.2 s |
| SmolLM2-360M, 271 MB | 5 of 12 | 0.7 s |
| SmolLM2-135M, 145 MB | 4 of 12 | 0.3 s |
| Julia-1 | 8–9 of 12, some wrong answers at full confidence | 0.3 s |

Every reply had the right JSON shape. Only Qwen3.5 was good enough to be useful. Its draft scheme was sensible but invented absolute paths, so dataman must reject those. Julia is fine for testing the connection, not for judging quality. Tests therefore check shape and handling, never exact answers.

- **CI** runs this in its own job on Linux x64, with the download cached by checksum. It runs nightly and when classifier code changes.
- **The commit hook** uses a built-in mock server instead: offline, instant, and able to send broken, slow or hostile replies.
- llama.cpp has no ready-made build for Intel Macs, so developers there install it themselves.

## 14. Hook, CI and releases

**Commit hook.** Runs formatting, lints, the full build and the full test suite on **exactly what you are committing**, not on unfinished edits in the folder. I tested this method.

- **Fast and bounded:** target about 60 seconds once built, stopped at 5 minutes. No network, few random cases, the mock AI server. Long fuzzing, power-loss, scale and real-filesystem tests run in CI.
- **Installing:** `cargo xtask setup`, once per clone, on every OS. It points Git at `.githooks/` and installs the pinned test runner. On Windows, Git's bundled shell runs the hook. Linux and macOS need the file's executable bit, which is stored in the repository.
- **Limit:** `git commit --no-verify` skips any hook, so the same checks are required in CI.

**Every pull request:** format, clippy with warnings as errors, missing-docs check, translation check, crate-boundary check, tests on Linux, macOS and Windows, short fuzzing, licence and security checks, and a check that `ARCHITECTURE.md` changed when the crates did.

**Release,** on a version tag: build six targets, test each binary, then publish checksums, build provenance and a software bill of materials. Everything uploads to a draft first.

| | x64 | arm64 |
|---|---|---|
| Linux | static (musl) | static (musl) |
| macOS | yes, while GitHub offers Intel runners (about mid-2028) | yes |
| Windows | yes | yes |

**Unsigned builds:** macOS blocks them when downloaded in a browser, and Windows shows a strong warning. The README leads with a `curl` install and explains both.

**README outline:** what it is, screenshot, install, first catalog, common tasks, history and undo, MCP setup with the access levels, languages, optional ffmpeg, privacy, the HEIC patent note, licence. French and Spanish versions sit beside it as `README.fr.md` and `README.es.md`.

## 15. Pull requests, in order

| PR | Delivers | Done when |
|---|---|---|
| 1 Foundation | Workspace, CI, commit hook, docs, logo | All six targets build and run `--version`; the hook blocks a broken commit on each OS |
| 2 Models and config | Types, paths, data folder, JSON files | Odd names round-trip exactly; damaged config is reported, never replaced |
| 3 Logs and languages | Compressed logs, crash reports, three languages | Logs survive a kill; a missing translation fails CI |
| 4 Store | Both databases, operation recording | Killing the writer mid-batch loses at most that batch |
| 5 Platform | Devices, identity, rename, links, trash | Same test suite passes on three OSes |
| 6 Workers | Queues, cancellation, single-pass reader | A hung device blocks nothing else; benchmarks recorded |
| 7 Catalog | `catalog`, `devices` | A killed scan resumes to the same result; cloud files are never downloaded |
| 8 Stats | `stats`, `find`, `history` list, preview binaries | Matches independently counted totals |
| 9 TUI | Home, catalog wizard, progress, stats | Passes the UI stall test; usable at 80 by 24 in all three languages |
| 10 Plan engine | Plan, approve, commit, resume, folder watching during a plan | Passes the kill-at-every-step and watch tests |
| 11 Undo | Undo by command, group and file | Passes the undo tests, including partial undo after outside changes |
| 12 Exact dedupe | First file-changing feature | Never removes the last copy, including through links |
| 13 Similarity | Near-duplicates, HEIC, previews | Measured on a labelled sample set |
| 14 Patches | Create, restore, verify | Exact restore after every interruption |
| 15 Organize | Schemes, clash styles, units, staging | Same contents; names change only for real clashes |
| 16 Secrets | Master password | The planted-password search finds nothing |
| 17 Classifiers | LLM, decision models, test servers | Works offline without them; bad replies are harmless |
| 18 Archives | Nested files, passwords | Zip bombs and hostile paths are contained |
| 19 Consolidate | Combined plan | Same result as running the steps one by one |
| 20 MCP | Server and access levels | No tool works above its level, on old and new clients |
| 21 Live | Whole-system watching on top of PR 10's watcher, Linux helper | Catches up after dropped events and restarts; declining works on each OS |
| 22 Video and ffmpeg | Install step, video similarity | Works, and fails cleanly, offline and with a bad download |
| 23 Release | Workflow, translated READMEs, scale test | v1.0 binaries installed and run on each OS |

- **PRs 10 and 11 need the closest review.** Everything that changes files depends on them, and undo exists before the first such feature.
- **Hard dependencies:** 11, 12, 14, 15, 19 and 20 need 10; 14 needs 13; 17 needs 15 and 16; 18 needs 16; 19 needs 12 and 15; 21 needs 10; 22 needs 13.
- **After PR 8** the tool is already useful and can't change your files.
- Every pull request updates `ARCHITECTURE.md`, documents all new types and functions, adds its texts in three languages, and adds tests.

## 16. Risks

| Risk | Response |
|---|---|
| A bug loses user files | Trash by default, recheck before acting, kill-at-every-step tests, undo before any changing feature |
| People expect undo to bring back everything | Say before approval what can't be undone; prefer the trash |
| Full tests on every commit get slow and people skip them | Time limit, mock servers, long tests in CI, same checks required there |
| "Whole system" misses files | Coverage screen; scheduled sweeps |
| An agent at `full` access is misled by a file name | Lowest level by default, `--root`, trash, history and undo |
| Forgotten master password | Can't be recovered; warned when it is set |
| The Linux helper runs with admin rights | Tiny, does one thing, exits at once, reviewed separately |
| HEIC and decision-model code is only months old | Behind small interfaces, with fallbacks, limits and fuzzing |
| HEVC patents | Stated in the README; a build option leaves HEIC out |
| The ffmpeg build is altered or withdrawn | Fixed checksum; system ffmpeg and the manual link still work |
| Moving files breaks shortcuts, playlists or app libraries | Move units and companions together, warn about symlinks, offer undo |
| Editing a keeper breaks its patches | Clone where possible, otherwise warn; `patch verify` |
| Similarity search slows down at 10 million files | Compare only within a type and similar size, skip compressed data; benchmark in PR 13 |
| Windows or macOS behaves differently than documented | Nothing was tested on a real one yet; real-filesystem tests in CI from PR 5 |

## 17. Still open

Nothing blocks PR 1. The second table in section 1 lists the choices I made for you.
