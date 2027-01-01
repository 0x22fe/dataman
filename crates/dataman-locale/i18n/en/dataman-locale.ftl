language-name = English
language-en = English
language-fr = French
language-es = Spanish

yes = Yes
no = No

foundation-ready = dataman { $version } is the project foundation. The TUI, CLI commands and MCP server land in later pull requests.
foundation-help = Run `dataman --help` for usage.

file-count = { $count ->
    [one] { $count } file
   *[other] { $count } files
}
folder-count = { $count ->
    [one] { $count } folder
   *[other] { $count } folders
}

error-generic = Something went wrong: { $message }
error-data-folder = Cannot open the dataman data folder: { $message }
error-config = The configuration file is damaged: { $message }
error-catalog-damaged = The catalog is damaged. Scanning again will rebuild it. Your files are not at risk.
error-journal-damaged = The history database is damaged. The damaged file was kept. File changes are stopped until the restored history is compared with the disk.
error-journal-compared = The restored history was compared with the disk. File changes stay stopped until recovery finishes.
error-journal-unreadable = The history database cannot be opened: { $message }
error-network-data-folder = The data folder cannot live on a network drive.
store-ready = Catalog and history databases are open.

logs-path = Logs are stored in { $path }
logs-export-preview = Review this redacted export before saving it.
logs-export-saved = Saved the redacted logs to { $path }

busy = Busy
waiting-for-device = Waiting for { $device }: { $seconds } s
stuck-keep-waiting = Keep waiting
stuck-skip-file = Skip this file
stuck-skip-device = Skip this device
device-unavailable = { $device } is unavailable
analysis-cancelled = Analysis cancelled
analysis-timed-out = Read timed out

device-count = { $count ->
    [one] { $count } device
   *[other] { $count } devices
}
device-line = { $path } ({ $class }, { $fs })
catalog-listing = Listing names and metadata…
catalog-finished = Cataloged { $files } files ({ $bytes } bytes).
catalog-interrupted = Catalog interrupted. Run `dataman catalog --resume` to continue.
error-live-unavailable = Live cataloging is not available yet.
error-nothing-to-resume = There is no unfinished catalog to resume.
error-catalog-busy = Another catalog is already running.

stats-progress = Reading the catalog…
stats-totals = { $files } files, { $bytes } bytes, { $allocated } bytes used on disk.
stats-breakdown = By { $by }
stats-breakdown-line = { $name }: { $files } files, { $bytes } bytes
stats-largest-files = Largest files
stats-largest-folders = Largest folders
stats-largest-line = { $path } ({ $bytes } bytes)
stats-duplicates = Duplicate savings from the catalog: { $bytes } bytes.
stats-near-duplicates = Near-duplicate savings from the catalog: { $bytes } bytes.
stats-compression = Estimated compression savings: { $bytes } bytes (estimate).
stats-coverage = Coverage: { $analyzed } analyzed, { $pending } pending, { $skipped } skipped, { $failed } failed.
stats-errors = { $count ->
    [one] { $count } catalog error
   *[other] { $count } catalog errors
}
stats-error-line = { $path }: { $message }

find-progress = Searching the catalog…
find-count = { $count ->
    [one] { $count } match
   *[other] { $count } matches
}
find-line = { $path } ({ $bytes } bytes, { $mime })

history-progress = Reading history…
history-empty = No operations to show.
history-line = { $id }  { $command }  { $status }  { $when }
history-show-header = Operation { $id }: { $command }
history-show-status = Status: { $status }
history-show-when = Started: { $when }
history-show-settings = Settings: { $settings }
history-show-totals = Files seen { $seen }, changed { $changed }, skipped { $skipped }, failed { $failed }.
history-show-error = Error: { $message }
history-file-line = { $kind } { $path } ({ $state })
history-details-removed = Details were removed. This operation can't be undone.
history-show-undone = Undone { $undone }, still undoable { $undoable }.
history-undo-progress = Building the undo plan…
history-undo-plan = Undo plan { $id }. Digest: { $digest }
history-undo-ready = { $ready } ready, { $choice } need a choice, { $blocked } not possible.
history-undo-item = { $path }: { $readiness } ({ $reason })
history-undo-later = Later change: undo this first.
error-undo-unavailable = Undo is not available yet.
error-details-removed = Details were removed from operation { $id }; it can't be undone.
error-nothing-to-undo = Nothing in operation { $id } can be undone.
error-prune-unavailable = History prune is not available yet.
error-history-missing = There is no operation { $id }.
error-bad-size = Cannot read size { $value }.
error-bad-date = Cannot read date { $value }.
error-bad-command = Unknown command { $name }.

plan-progress = Reading the plan…
plan-empty = No plans to show.
plan-line = { $id }  { $kind }  { $state }  { $changes } changes
plan-show-header = Plan { $id }: { $kind } ({ $state })
plan-show-digest = Digest: { $digest }
plan-show-approved = Approved: { $approved }
plan-change-line = { $sequence } { $kind } { $path } ({ $approval }, { $state })
plan-approve-done = Approved plan { $id }. Digest: { $digest }
plan-commit-confirm = Commit this plan? 
plan-commit-done = Committed plan { $id }: { $changed } changed, { $skipped } skipped ({ $state }).
plan-paused = Plan paused.
plan-abandoned = Plan abandoned. Files already changed stay as they are.
error-commit-busy = Another commit is already running.
error-plan-missing = There is no plan { $id }.
error-plan-state = Plan { $id } is { $state }.
error-needs-approval = This plan needs approval.
error-digest-mismatch = The approval digest does not match the plan.
error-needs-attention = Plan { $id } needs attention.
error-changes-blocked = File changes are stopped until the journal is recovered.
error-safety = This change was refused: { $message }
error-paused = The commit was paused.

dedupe-progress = Looking for exact copies…
dedupe-plan = Dedupe plan { $id }. Digest: { $digest }
dedupe-totals = { $sets } sets, { $removals } copies to remove, { $bytes } bytes.
dedupe-set = { $title }: { $copies } copies, { $bytes } bytes. { $reason }
dedupe-name = { $action } { $path }
dedupe-keep = KEEP
dedupe-remove = REMOVE
dedupe-empty = { $count } empty files listed separately. They are not duplicates.
dedupe-approve-hint = Approve the plan, then commit it. Disk files stay unchanged until commit.
dedupe-keep-one = Keep one copy and remove the rest.
dedupe-keep-sensitive = Sensitive files are kept.
dedupe-keep-system = System files are never changed.
dedupe-keep-project = Copies inside a project folder are kept.
dedupe-keep-application = Application files need to be turned on.
dedupe-keep-near = Near-duplicates are listed and kept. Patches land later.
dedupe-patch-near = Keep one copy and store the others as patches.
dedupe-patch-offer = Similar photos or audio. A patch is offered if it saves enough.
dedupe-patch-saving = A patch would save { $bytes } bytes.
dedupe-preview = { $line }
patch-plan = Patch plan { $id }. Digest: { $digest }
patch-saving = { $original } from keeper { $keeper } as { $patch }. Saves { $saving } bytes. Patch is { $patch_bytes } bytes.
patch-clone-warning-plain = If you edit or delete the kept file, this one can't be restored.
patch-clone-warning = { $detail }
patch-list-empty = No recorded patches.
patch-list-line = { $patch } keeps { $keeper }
patch-verify-ok = { $path } restores exactly.
patch-verify-failed = { $path } did not restore.
error-near-unavailable = Near-duplicate search is not available yet.
error-delete-all-confirm = Removing every copy needs --confirm-delete-all.

month-1 = January
month-2 = February
month-3 = March
month-4 = April
month-5 = May
month-6 = June
month-7 = July
month-8 = August
month-9 = September
month-10 = October
month-11 = November
month-12 = December
date-long = { $day } { $month } { $year }

tui-home-title = Home
tui-resume-title = Unfinished work
tui-unavailable-title = Not available
tui-wizard-title = Catalog
tui-progress-title = Progress
tui-stats-title = Stats
tui-history-title = History
tui-plan-title = Plans
tui-help-title = Help
tui-catalog = Catalog
tui-deduplicate = Deduplicate
tui-organize = Organize
tui-consolidate = Consolidate
tui-stats = Stats
tui-history = History
tui-plan = Plans
tui-unavailable = unavailable
tui-unavailable-body = { $name } is not available yet.
tui-catalog-age = Catalog age: { $hours } h
tui-catalog-never = No finished catalog yet.
tui-unfinished = Unfinished work is waiting.
tui-resume-body = A previous catalog, wizard or plan did not finish. Resume it?
tui-resume-keys = y resume    n start fresh    Esc back
tui-hints-home = arrows move   Enter open   ? help   Esc back
tui-hints-wizard = Enter next   Space toggle   ? help   Esc back
tui-hints-progress = p pause   1 wait   2 skip file   3 skip device   ? help   Esc back
tui-hints-help = ? or Esc close help
tui-hints-plan = arrows move   a or Enter approve   ? help   Esc back
tui-hints-history = arrows move   Enter open   U preview undo   ? help   Esc back
tui-history-undone = Undone { $undone } of { $changed }
tui-history-undo-plan = Undo plan { $id }. Approve it on Plans.
tui-history-file = { $kind } { $path } ({ $undo })
tui-plan-empty = No saved plans.
tui-plan-digest = Digest { $digest }. Approved: { $approved }
tui-plan-approve = a or Enter approves this plan.
tui-help-body = Arrows move. Enter opens. Esc goes back. ? shows this help. Mouse is optional.
tui-dedupe-title = Deduplicate
tui-hints-dedupe = arrows move   a approve   p patch   c commit   ? help   Esc back
tui-dedupe-folders = Choose folders to search for exact copies.
tui-dedupe-mode = Exact copies, or near-duplicates too. Space toggles. Enter continues.
tui-dedupe-near = Also find near-duplicates
tui-dedupe-types = Types. Leave empty for every type. Example: image,text
tui-dedupe-types-all = Every type
tui-dedupe-removal = Removal. Space toggles trash or delete. a toggles application files.
tui-dedupe-remove = Remove
tui-dedupe-summary = Summary. Enter builds the plan. Disk files stay unchanged.
tui-dedupe-review = { $sets } sets, { $removals } copies to remove.
tui-dedupe-empty = No dedupe plan yet.
tui-dedupe-none = No exact copies found.
tui-dedupe-approved = Plan approved. Press c to commit.
tui-wizard-folders = Choose folders to catalog.
tui-wizard-devices = Devices. Space toggles excluded network and cloud classes.
tui-wizard-analyze = What to analyze. Space toggles metadata only.
tui-wizard-archives = Archives. Space cycles off, user, all.
tui-wizard-content = System and app content. Space toggles system. a toggles apps.
tui-wizard-live = Live cataloging is not available yet.
tui-wizard-summary = Summary. Enter starts the catalog.
tui-folder = Folder:
tui-exclude-network = Exclude network and cloud devices
tui-metadata-only = Metadata only
tui-archives = Archives
tui-archives-later = Looking inside archives lands in a later pull request.
tui-include-system = Include system content
tui-include-app = Include application content
tui-live-unavailable = Live cataloging is not available yet.
tui-summary-run = Enter runs the catalog.
tui-progress-files = Files: { $files }
tui-progress-bytes = Bytes: { $bytes }
tui-progress-speed = Speed: { $speed } B/s
tui-progress-eta = Time left: { $seconds } s
tui-progress-eta-unknown = Time left: counting files…
tui-progress-current = Current file: { $path }
tui-progress-errors = ! { $count } errors
tui-stuck-prompt = Stuck on { $device } for { $seconds } s. Choose:
tui-paused = Paused
tui-catalog-done = Catalog finished.
tui-stats-empty = No stats yet. Catalog first.
tui-last-key = Last key: { $key }
tui-needs-terminal = The TUI needs a terminal. Run a command, or start dataman from a terminal.
error-tui = The terminal interface failed: { $message }

organize-progress = Building an organize plan…
organize-plan = Plan { $id }. Digest { $digest }.
organize-totals = { $moves } moves, { $left } left in place.
organize-move = { $from } -> { $to } (renamed: { $renamed })
organize-unit = Unit: { $path }
organize-left = Left in place: { $path }
organize-warning = ! { $message }
organize-symlink = Symlink that the move would break: { $path }
organize-cross-volume = Some files are on another volume. Pass --allow-cross-volume to copy, verify and remove them.
organize-approve-hint = Approve the plan, then commit it. Disk files stay unchanged until then.
scheme-empty = No schemes to show.
scheme-line = { $name }
scheme-show = Scheme { $name }
scheme-folder = Folder { $name }
scheme-created = Saved scheme { $name }.
scheme-valid = Scheme { $name } is valid.
scheme-suggest-later = Scheme suggestions need a model server and land in a later pull request.
error-bad-clash = Unknown clash style { $value }.
tui-organize-title = Organize
tui-hints-organize = a approve   c commit   ? help   Esc back
tui-organize-folders = Choose folders to organize.
tui-organize-scheme = Scheme. Space switches os and topic.
tui-organize-scheme-name = Scheme
tui-organize-clash = Clash style. Space cycles the styles.
tui-organize-into = Destination. Leave empty to use the first folder. Space toggles other volumes.
tui-organize-cross = Allow copy across volumes
tui-organize-summary = Summary. Enter builds the plan. Disk files stay unchanged.
tui-organize-empty = No organize plan yet.
tui-organize-review = { $moves } moves, { $left } left in place.
