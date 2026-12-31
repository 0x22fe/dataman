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
