language-name = Français
language-en = Anglais
language-fr = Français
language-es = Espagnol

yes = Oui
no = Non

foundation-ready = dataman { $version } constitue la base du projet. L'interface texte, les commandes et le serveur MCP arriveront dans des pull requests ultérieures.
foundation-help = Exécutez `dataman --help` pour obtenir l'aide.

file-count = { $count ->
    [one] { $count } fichier
   *[other] { $count } fichiers
}
folder-count = { $count ->
    [one] { $count } dossier
   *[other] { $count } dossiers
}

error-generic = Une erreur s'est produite : { $message }
error-data-folder = Impossible d'ouvrir le dossier de données de dataman : { $message }
error-config = Le fichier de configuration est endommagé : { $message }
error-catalog-damaged = Le catalogue est endommagé. Une nouvelle analyse le reconstruira. Vos fichiers ne sont pas en danger.
error-journal-damaged = La base d'historique est endommagée. Le fichier endommagé a été conservé. Les modifications de fichiers sont arrêtées jusqu'à ce que l'historique restauré soit comparé au disque.
error-journal-compared = L'historique restauré a été comparé au disque. Les modifications de fichiers restent arrêtées jusqu'à la fin de la récupération.
error-journal-unreadable = Impossible d'ouvrir la base d'historique : { $message }
error-network-data-folder = Le dossier de données ne peut pas se trouver sur un lecteur réseau.
store-ready = Les bases du catalogue et de l'historique sont ouvertes.

logs-path = Les journaux sont enregistrés dans { $path }
logs-export-preview = Vérifiez cet export anonymisé avant de l'enregistrer.
logs-export-saved = Les journaux anonymisés ont été enregistrés dans { $path }

busy = Occupé
waiting-for-device = En attente de { $device } : { $seconds } s
stuck-keep-waiting = Continuer d'attendre
stuck-skip-file = Ignorer ce fichier
stuck-skip-device = Ignorer ce périphérique
device-unavailable = { $device } est indisponible
analysis-cancelled = Analyse annulée
analysis-timed-out = Lecture expirée

device-count = { $count ->
    [one] { $count } périphérique
   *[other] { $count } périphériques
}
device-line = { $path } ({ $class }, { $fs })
catalog-listing = Liste des noms et des métadonnées…
catalog-finished = { $files } fichiers catalogués ({ $bytes } octets).
catalog-interrupted = Catalogue interrompu. Exécutez `dataman catalog --resume` pour continuer.
error-live-unavailable = Le catalogue en direct n'est pas encore disponible.
error-nothing-to-resume = Aucun catalogue inachevé à reprendre.
error-catalog-busy = Un autre catalogue est déjà en cours.

month-1 = janvier
month-2 = février
month-3 = mars
month-4 = avril
month-5 = mai
month-6 = juin
month-7 = juillet
month-8 = août
month-9 = septembre
month-10 = octobre
month-11 = novembre
month-12 = décembre
date-long = { $day } { $month } { $year }
