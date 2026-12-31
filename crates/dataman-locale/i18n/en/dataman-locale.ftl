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
error-undo-unavailable = Undo is not available yet.
error-prune-unavailable = History prune is not available yet.
error-history-missing = There is no operation { $id }.
error-bad-size = Cannot read size { $value }.
error-bad-date = Cannot read date { $value }.
error-bad-command = Unknown command { $name }.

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
