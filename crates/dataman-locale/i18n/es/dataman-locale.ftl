language-name = Español
language-en = Inglés
language-fr = Francés
language-es = Español

yes = Sí
no = No

foundation-ready = dataman { $version } es la base del proyecto. La interfaz de texto, los comandos y el servidor MCP llegarán en pull requests posteriores.
foundation-help = Ejecute `dataman --help` para ver el uso.

file-count = { $count ->
    [one] { $count } archivo
   *[other] { $count } archivos
}
folder-count = { $count ->
    [one] { $count } carpeta
   *[other] { $count } carpetas
}

error-generic = Se produjo un error: { $message }
error-data-folder = No se puede abrir la carpeta de datos de dataman: { $message }
error-config = El archivo de configuración está dañado: { $message }
error-catalog-damaged = El catálogo está dañado. Un nuevo análisis lo reconstruirá. Sus archivos no corren peligro.
error-journal-damaged = La base de historial está dañada. Se conservó el archivo dañado. Los cambios de archivos se detienen hasta comparar el historial restaurado con el disco.
error-journal-compared = El historial restaurado se comparó con el disco. Los cambios de archivos siguen detenidos hasta que termine la recuperación.
error-journal-unreadable = No se puede abrir la base de historial: { $message }
error-network-data-folder = La carpeta de datos no puede estar en una unidad de red.
store-ready = Las bases del catálogo y del historial están abiertas.

logs-path = Los registros se guardan en { $path }
logs-export-preview = Revise esta exportación anonimizada antes de guardarla.
logs-export-saved = Los registros anonimizados se guardaron en { $path }

busy = Ocupado
waiting-for-device = Esperando a { $device }: { $seconds } s
stuck-keep-waiting = Seguir esperando
stuck-skip-file = Omitir este archivo
stuck-skip-device = Omitir este dispositivo
device-unavailable = { $device } no está disponible
analysis-cancelled = Análisis cancelado
analysis-timed-out = La lectura agotó el tiempo

device-count = { $count ->
    [one] { $count } dispositivo
   *[other] { $count } dispositivos
}
device-line = { $path } ({ $class }, { $fs })
catalog-listing = Listando nombres y metadatos…
catalog-finished = Se catalogaron { $files } archivos ({ $bytes } bytes).
catalog-interrupted = Catálogo interrumpido. Ejecute `dataman catalog --resume` para continuar.
error-live-unavailable = El catálogo en vivo aún no está disponible.
error-nothing-to-resume = No hay un catálogo sin terminar para reanudar.
error-catalog-busy = Ya hay otro catálogo en ejecución.

stats-progress = Leyendo el catálogo…
stats-totals = { $files } archivos, { $bytes } bytes, { $allocated } bytes usados en disco.
stats-breakdown = Por { $by }
stats-breakdown-line = { $name }: { $files } archivos, { $bytes } bytes
stats-largest-files = Archivos más grandes
stats-largest-folders = Carpetas más grandes
stats-largest-line = { $path } ({ $bytes } bytes)
stats-duplicates = Ahorro por duplicados según el catálogo: { $bytes } bytes.
stats-near-duplicates = Ahorro por casi duplicados según el catálogo: { $bytes } bytes.
stats-compression = Ahorro de compresión estimado: { $bytes } bytes (estimación).
stats-coverage = Cobertura: { $analyzed } analizados, { $pending } pendientes, { $skipped } omitidos, { $failed } fallidos.
stats-errors = { $count ->
    [one] { $count } error de catálogo
   *[other] { $count } errores de catálogo
}
stats-error-line = { $path }: { $message }

find-progress = Buscando en el catálogo…
find-count = { $count ->
    [one] { $count } coincidencia
   *[other] { $count } coincidencias
}
find-line = { $path } ({ $bytes } bytes, { $mime })

history-progress = Leyendo el historial…
history-empty = No hay operaciones que mostrar.
history-line = { $id }  { $command }  { $status }  { $when }
history-show-header = Operación { $id }: { $command }
history-show-status = Estado: { $status }
history-show-when = Inicio: { $when }
history-show-settings = Ajustes: { $settings }
history-show-totals = Archivos vistos { $seen }, cambiados { $changed }, omitidos { $skipped }, fallidos { $failed }.
history-show-error = Error: { $message }
history-file-line = { $kind } { $path } ({ $state })
history-details-removed = Se eliminaron los detalles. Esta operación no se puede deshacer.
history-show-undone = Deshechos { $undone }, aún se pueden deshacer { $undoable }.
history-undo-progress = Preparando el plan para deshacer…
history-undo-plan = Plan para deshacer { $id }. Resumen: { $digest }
history-undo-ready = { $ready } listos, { $choice } necesitan una elección, { $blocked } no se pueden deshacer.
history-undo-item = { $path }: { $readiness } ({ $reason })
history-undo-later = Cambio posterior: deshacer esto primero.
error-undo-unavailable = Deshacer aún no está disponible.
error-details-removed = Se eliminaron los detalles de la operación { $id }; no se puede deshacer.
error-nothing-to-undo = Nada de la operación { $id } se puede deshacer.
error-prune-unavailable = La limpieza del historial aún no está disponible.
error-history-missing = No existe la operación { $id }.
error-bad-size = No se puede leer el tamaño { $value }.
error-bad-date = No se puede leer la fecha { $value }.
error-bad-command = Comando desconocido { $name }.

plan-progress = Leyendo el plan…
plan-empty = No hay planes que mostrar.
plan-line = { $id }  { $kind }  { $state }  { $changes } cambios
plan-show-header = Plan { $id }: { $kind } ({ $state })
plan-show-digest = Resumen: { $digest }
plan-show-approved = Aprobado: { $approved }
plan-change-line = { $sequence } { $kind } { $path } ({ $approval }, { $state })
plan-approve-done = Plan { $id } aprobado. Resumen: { $digest }
plan-commit-confirm = ¿Confirmar este plan? 
plan-commit-done = Plan { $id } confirmado: { $changed } cambiados, { $skipped } omitidos ({ $state }).
plan-paused = Plan en pausa.
plan-abandoned = Plan abandonado. Los archivos ya cambiados se quedan como están.
error-commit-busy = Ya hay otra confirmación en curso.
error-plan-missing = No existe el plan { $id }.
error-plan-state = El plan { $id } está { $state }.
error-needs-approval = Este plan necesita aprobación.
error-digest-mismatch = El resumen de aprobación no coincide con el plan.
error-needs-attention = El plan { $id } necesita atención.
error-changes-blocked = Los cambios de archivos están detenidos hasta recuperar el historial.
error-safety = Este cambio fue rechazado: { $message }
error-paused = La confirmación se pausó.

dedupe-progress = Buscando copias exactas…
dedupe-plan = Plan de deduplicación { $id }. Resumen: { $digest }
dedupe-totals = { $sets } conjuntos, { $removals } copias a quitar, { $bytes } bytes.
dedupe-set = { $title }: { $copies } copias, { $bytes } bytes. { $reason }
dedupe-name = { $action } { $path }
dedupe-keep = CONSERVAR
dedupe-remove = QUITAR
dedupe-empty = { $count } archivos vacíos listados aparte. No son duplicados.
dedupe-approve-hint = Apruebe el plan y luego confírmelo. Los archivos no cambian hasta la confirmación.
dedupe-keep-one = Conservar una copia y quitar el resto.
dedupe-keep-sensitive = Los archivos sensibles se conservan.
dedupe-keep-system = Los archivos del sistema nunca se cambian.
dedupe-keep-project = Las copias dentro de una carpeta de proyecto se conservan.
dedupe-keep-application = Hay que activar los archivos de aplicación.
dedupe-keep-near = Los casi duplicados se listan y se conservan. Los parches llegarán después.
dedupe-patch-near = Conservar una copia y guardar las demás como parches.
dedupe-patch-offer = Fotos o audio similares. Se ofrece un parche si ahorra bastante.
dedupe-patch-saving = Un parche ahorraría { $bytes } bytes.
dedupe-preview = { $line }
patch-plan = Plan de parche { $id }. Resumen: { $digest }
patch-saving = { $original } desde el archivo conservado { $keeper } como { $patch }. Ahorra { $saving } bytes. El parche ocupa { $patch_bytes } bytes.
patch-clone-warning-plain = Si edita o borra el archivo conservado, este no se podrá restaurar.
patch-clone-warning = { $detail }
patch-list-empty = No hay parches registrados.
patch-list-line = { $patch } conserva { $keeper }
patch-verify-ok = { $path } se restaura exactamente.
patch-verify-failed = { $path } no se pudo restaurar.
error-near-unavailable = La búsqueda de casi duplicados aún no está disponible.
error-delete-all-confirm = Quitar todas las copias requiere --confirm-delete-all.

month-1 = enero
month-2 = febrero
month-3 = marzo
month-4 = abril
month-5 = mayo
month-6 = junio
month-7 = julio
month-8 = agosto
month-9 = septiembre
month-10 = octubre
month-11 = noviembre
month-12 = diciembre
date-long = { $day } { $month } { $year }

tui-home-title = Inicio
tui-resume-title = Trabajo sin terminar
tui-unavailable-title = No disponible
tui-wizard-title = Catálogo
tui-progress-title = Progreso
tui-stats-title = Stats
tui-history-title = Historial
tui-plan-title = Planes
tui-help-title = Ayuda
tui-catalog = Catálogo
tui-deduplicate = Deduplicar
tui-organize = Organizar
tui-consolidate = Consolidar
tui-stats = Stats
tui-history = Historial
tui-plan = Planes
tui-unavailable = no disponible
tui-unavailable-body = { $name } aún no está disponible.
tui-catalog-age = Edad del catálogo: { $hours } h
tui-catalog-never = Aún no hay un catálogo terminado.
tui-unfinished = Hay trabajo sin terminar.
tui-resume-body = Un catálogo, asistente o plan anterior no terminó. ¿Reanudarlo?
tui-resume-keys = s reanudar    n empezar de nuevo    Esc volver
tui-hints-home = flechas mover   Intro abrir   ? ayuda   Esc volver
tui-hints-wizard = Intro siguiente   Espacio cambiar   ? ayuda   Esc volver
tui-hints-progress = p pausa   1 esperar   2 omitir archivo   3 omitir dispositivo   ? ayuda   Esc volver
tui-hints-help = ? o Esc cierra la ayuda
tui-hints-plan = flechas mover   a o Intro aprobar   ? ayuda   Esc volver
tui-hints-history = flechas mover   Intro abrir   U vista previa de deshacer   ? ayuda   Esc volver
tui-history-undone = Deshechos { $undone } de { $changed }
tui-history-undo-plan = Plan para deshacer { $id }. Apruébelo en Planes.
tui-history-file = { $kind } { $path } ({ $undo })
tui-plan-empty = No hay planes guardados.
tui-plan-digest = Resumen { $digest }. Aprobado: { $approved }
tui-plan-approve = a o Intro aprueba este plan.
tui-help-body = Las flechas mueven. Intro abre. Esc vuelve. ? muestra esta ayuda. El ratón es opcional.
tui-dedupe-title = Deduplicar
tui-hints-dedupe = flechas mover   a aprobar   p parche   c confirmar   ? ayuda   Esc volver
tui-dedupe-folders = Elija las carpetas donde buscar copias exactas.
tui-dedupe-mode = Copias exactas, o también casi duplicados. Espacio cambia. Intro continúa.
tui-dedupe-near = Buscar también casi duplicados
tui-dedupe-types = Tipos. Déjelo vacío para todos los tipos. Ejemplo: image,text
tui-dedupe-types-all = Todos los tipos
tui-dedupe-removal = Retirada. Espacio cambia papelera o borrado. a cambia archivos de aplicación.
tui-dedupe-remove = Quitar
tui-dedupe-summary = Resumen. Intro construye el plan. Los archivos no cambian.
tui-dedupe-review = { $sets } conjuntos, { $removals } copias a quitar.
tui-dedupe-empty = Aún no hay un plan de deduplicación.
tui-dedupe-none = No se encontraron copias exactas.
tui-dedupe-approved = Plan aprobado. Pulse c para confirmar.
tui-wizard-folders = Elija las carpetas que catalogar.
tui-wizard-devices = Dispositivos. Espacio excluye las clases de red y nube.
tui-wizard-analyze = Qué analizar. Espacio cambia a solo metadatos.
tui-wizard-archives = Archivos. Espacio recorre off, user, all.
tui-wizard-content = Contenido del sistema y de aplicaciones. Espacio cambia el sistema. a cambia las aplicaciones.
tui-wizard-live = El catálogo en vivo aún no está disponible.
tui-wizard-summary = Resumen. Intro inicia el catálogo.
tui-folder = Carpeta:
tui-exclude-network = Excluir dispositivos de red y nube
tui-metadata-only = Solo metadatos
tui-archives = Archivos
tui-archives-later = Mirar dentro de los archivos llegará en una pull request posterior.
tui-include-system = Incluir contenido del sistema
tui-include-app = Incluir contenido de aplicaciones
tui-live-unavailable = El catálogo en vivo aún no está disponible.
tui-summary-run = Intro ejecuta el catálogo.
tui-progress-files = Archivos: { $files }
tui-progress-bytes = Bytes: { $bytes }
tui-progress-speed = Velocidad: { $speed } B/s
tui-progress-eta = Tiempo restante: { $seconds } s
tui-progress-eta-unknown = Tiempo restante: contando archivos…
tui-progress-current = Archivo actual: { $path }
tui-progress-errors = ! { $count } errores
tui-stuck-prompt = Atascado en { $device } desde hace { $seconds } s. Elija:
tui-paused = En pausa
tui-catalog-done = Catálogo terminado.
tui-stats-empty = Aún no hay stats. Catalogue primero.
tui-last-key = Última tecla: { $key }
tui-needs-terminal = La interfaz de texto necesita un terminal. Ejecute un comando, o inicie dataman desde un terminal.
error-tui = La interfaz de texto falló: { $message }

organize-progress = Construyendo un plan de organización…
organize-plan = Plan { $id }. Resumen { $digest }.
organize-totals = { $moves } movimientos, { $left } dejados en su sitio.
organize-move = { $from } -> { $to } (renombrado: { $renamed })
organize-unit = Unidad: { $path }
organize-left = Dejado en su sitio: { $path }
organize-warning = ! { $message }
organize-symlink = Enlace simbólico que el movimiento rompería: { $path }
organize-cross-volume = Algunos archivos están en otro volumen. Pase --allow-cross-volume para copiarlos, verificarlos y quitarlos.
organize-approve-hint = Apruebe el plan y luego confírmelo. Los archivos no cambian hasta entonces.
scheme-empty = No hay esquemas que mostrar.
scheme-line = { $name }
scheme-show = Esquema { $name }
scheme-folder = Carpeta { $name }
scheme-created = Esquema { $name } guardado.
scheme-valid = El esquema { $name } es válido.
scheme-suggest-later = Las sugerencias de esquema necesitan un servidor de modelos y llegarán más adelante.
error-bad-clash = Estilo de conflicto desconocido { $value }.
tui-organize-title = Organizar
tui-hints-organize = a aprobar   c confirmar   ? ayuda   Esc volver
tui-organize-folders = Elija las carpetas que organizar.
tui-organize-scheme = Esquema. Espacio cambia os y topic.
tui-organize-scheme-name = Esquema
tui-organize-clash = Estilo de conflicto. Espacio recorre los estilos.
tui-organize-into = Destino. Déjelo vacío para usar la primera carpeta. Espacio permite otros volúmenes.
tui-organize-cross = Permitir copia a otro volumen
tui-organize-summary = Resumen. Intro construye el plan. Los archivos no cambian.
tui-organize-empty = Aún no hay un plan de organización.
tui-organize-review = { $moves } movimientos, { $left } dejados en su sitio.
