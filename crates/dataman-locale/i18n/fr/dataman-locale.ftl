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

stats-progress = Lecture du catalogue…
stats-totals = { $files } fichiers, { $bytes } octets, { $allocated } octets utilisés sur le disque.
stats-breakdown = Par { $by }
stats-breakdown-line = { $name } : { $files } fichiers, { $bytes } octets
stats-largest-files = Plus gros fichiers
stats-largest-folders = Plus gros dossiers
stats-largest-line = { $path } ({ $bytes } octets)
stats-duplicates = Économies de doublons d'après le catalogue : { $bytes } octets.
stats-near-duplicates = Économies de quasi-doublons d'après le catalogue : { $bytes } octets.
stats-compression = Économies de compression estimées : { $bytes } octets (estimation).
stats-coverage = Couverture : { $analyzed } analysés, { $pending } en attente, { $skipped } ignorés, { $failed } en échec.
stats-errors = { $count ->
    [one] { $count } erreur de catalogue
   *[other] { $count } erreurs de catalogue
}
stats-error-line = { $path } : { $message }

find-progress = Recherche dans le catalogue…
find-count = { $count ->
    [one] { $count } correspondance
   *[other] { $count } correspondances
}
find-line = { $path } ({ $bytes } octets, { $mime })

history-progress = Lecture de l'historique…
history-empty = Aucune opération à afficher.
history-line = { $id }  { $command }  { $status }  { $when }
history-show-header = Opération { $id } : { $command }
history-show-status = État : { $status }
history-show-when = Début : { $when }
history-show-settings = Réglages : { $settings }
history-show-totals = Fichiers vus { $seen }, modifiés { $changed }, ignorés { $skipped }, en échec { $failed }.
history-show-error = Erreur : { $message }
history-file-line = { $kind } { $path } ({ $state })
history-details-removed = Les détails ont été supprimés. Cette opération ne peut pas être annulée.
history-show-undone = Annulés { $undone }, encore annulables { $undoable }.
history-undo-progress = Préparation du plan d'annulation…
history-undo-plan = Plan d'annulation { $id }. Empreinte : { $digest }
history-undo-ready = { $ready } prêts, { $choice } demandent un choix, { $blocked } impossibles.
history-undo-item = { $path } : { $readiness } ({ $reason })
history-undo-later = Modification ultérieure : l'annuler d'abord.
error-undo-unavailable = L'annulation n'est pas encore disponible.
error-details-removed = Les détails de l'opération { $id } ont été supprimés ; elle ne peut pas être annulée.
error-nothing-to-undo = Rien dans l'opération { $id } ne peut être annulé.
error-prune-unavailable = Le nettoyage de l'historique n'est pas encore disponible.
error-history-missing = Il n'y a pas d'opération { $id }.
error-bad-size = Impossible de lire la taille { $value }.
error-bad-date = Impossible de lire la date { $value }.
error-bad-command = Commande inconnue { $name }.

plan-progress = Lecture du plan…
plan-empty = Aucun plan à afficher.
plan-line = { $id }  { $kind }  { $state }  { $changes } changements
plan-show-header = Plan { $id } : { $kind } ({ $state })
plan-show-digest = Empreinte : { $digest }
plan-show-approved = Approuvé : { $approved }
plan-change-line = { $sequence } { $kind } { $path } ({ $approval }, { $state })
plan-approve-done = Plan { $id } approuvé. Empreinte : { $digest }
plan-commit-confirm = Valider ce plan ? 
plan-commit-done = Plan { $id } validé : { $changed } modifiés, { $skipped } ignorés ({ $state }).
plan-paused = Plan en pause.
plan-abandoned = Plan abandonné. Les fichiers déjà modifiés restent tels quels.
error-commit-busy = Une autre validation est déjà en cours.
error-plan-missing = Il n'y a pas de plan { $id }.
error-plan-state = Le plan { $id } est { $state }.
error-needs-approval = Ce plan a besoin d'une approbation.
error-digest-mismatch = L'empreinte d'approbation ne correspond pas au plan.
error-needs-attention = Le plan { $id } demande votre attention.
error-changes-blocked = Les modifications de fichiers sont arrêtées jusqu'à la récupération de l'historique.
error-safety = Ce changement a été refusé : { $message }
error-paused = La validation a été mise en pause.

dedupe-progress = Recherche des copies exactes…
dedupe-plan = Plan de dédoublonnage { $id }. Empreinte : { $digest }
dedupe-totals = { $sets } ensembles, { $removals } copies à retirer, { $bytes } octets.
dedupe-set = { $title } : { $copies } copies, { $bytes } octets. { $reason }
dedupe-name = { $action } { $path }
dedupe-keep = GARDER
dedupe-remove = RETIRER
dedupe-empty = { $count } fichiers vides listés à part. Ce ne sont pas des doublons.
dedupe-approve-hint = Approuvez le plan, puis validez-le. Les fichiers restent inchangés jusqu'à la validation.
dedupe-keep-one = Garder une copie et retirer les autres.
dedupe-keep-sensitive = Les fichiers sensibles sont conservés.
dedupe-keep-system = Les fichiers système ne sont jamais modifiés.
dedupe-keep-project = Les copies dans un dossier de projet sont conservées.
dedupe-keep-application = Les fichiers d'application doivent être activés.
dedupe-keep-near = Les quasi-doublons sont listés et conservés. Les correctifs arriveront plus tard.
dedupe-patch-near = Garder une copie et stocker les autres comme correctifs.
dedupe-patch-offer = Photos ou audio similaires. Un correctif est proposé s'il économise assez.
dedupe-patch-saving = Un correctif économiserait { $bytes } octets.
dedupe-preview = { $line }
patch-plan = Plan de correctif { $id }. Empreinte : { $digest }
patch-saving = { $original } à partir du fichier gardé { $keeper } comme { $patch }. Économise { $saving } octets. Le correctif fait { $patch_bytes } octets.
patch-clone-warning-plain = Si vous modifiez ou supprimez le fichier gardé, celui-ci ne pourra pas être restauré.
patch-clone-warning = { $detail }
patch-list-empty = Aucun correctif enregistré.
patch-list-line = { $patch } garde { $keeper }
patch-verify-ok = { $path } se restaure exactement.
patch-verify-failed = { $path } n'a pas pu être restauré.
error-near-unavailable = La recherche de quasi-doublons n'est pas encore disponible.
error-delete-all-confirm = Retirer toutes les copies exige --confirm-delete-all.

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

tui-home-title = Accueil
tui-resume-title = Travail inachevé
tui-unavailable-title = Indisponible
tui-wizard-title = Catalogue
tui-progress-title = Progression
tui-stats-title = Stats
tui-history-title = Historique
tui-plan-title = Plans
tui-help-title = Aide
tui-catalog = Catalogue
tui-deduplicate = Dédoublonner
tui-organize = Organiser
tui-consolidate = Consolider
tui-stats = Stats
tui-history = Historique
tui-plan = Plans
tui-unavailable = indisponible
tui-unavailable-body = { $name } n'est pas encore disponible.
tui-catalog-age = Âge du catalogue : { $hours } h
tui-catalog-never = Aucun catalogue terminé pour l'instant.
tui-unfinished = Un travail inachevé attend.
tui-resume-body = Un catalogue, un assistant ou un plan précédent n'est pas terminé. Le reprendre ?
tui-resume-keys = o reprendre    n recommencer    Esc retour
tui-hints-home = flèches déplacer   Entrée ouvrir   ? aide   Esc retour
tui-hints-wizard = Entrée suivant   Espace basculer   ? aide   Esc retour
tui-hints-progress = p pause   1 attendre   2 ignorer le fichier   3 ignorer le périphérique   ? aide   Esc retour
tui-hints-help = ? ou Esc ferme l'aide
tui-hints-plan = flèches déplacer   a ou Entrée approuver   ? aide   Esc retour
tui-hints-history = flèches déplacer   Entrée ouvrir   U aperçu d'annulation   ? aide   Esc retour
tui-history-undone = Annulés { $undone } sur { $changed }
tui-history-undo-plan = Plan d'annulation { $id }. Approuvez-le dans Plans.
tui-history-file = { $kind } { $path } ({ $undo })
tui-plan-empty = Aucun plan enregistré.
tui-plan-digest = Empreinte { $digest }. Approuvé : { $approved }
tui-plan-approve = a ou Entrée approuve ce plan.
tui-help-body = Les flèches déplacent. Entrée ouvre. Esc revient. ? affiche cette aide. La souris est facultative.
tui-dedupe-title = Dédoublonner
tui-hints-dedupe = flèches déplacer   a approuver   p correctif   c valider   ? aide   Esc retour
tui-dedupe-folders = Choisissez les dossiers où chercher les copies exactes.
tui-dedupe-mode = Copies exactes, ou aussi les quasi-doublons. Espace bascule. Entrée continue.
tui-dedupe-near = Chercher aussi les quasi-doublons
tui-dedupe-types = Types. Laissez vide pour tous les types. Exemple : image,text
tui-dedupe-types-all = Tous les types
tui-dedupe-removal = Retrait. Espace bascule corbeille ou suppression. a bascule les fichiers d'application.
tui-dedupe-remove = Retirer
tui-dedupe-summary = Résumé. Entrée construit le plan. Les fichiers restent inchangés.
tui-dedupe-review = { $sets } ensembles, { $removals } copies à retirer.
tui-dedupe-empty = Pas encore de plan de dédoublonnage.
tui-dedupe-none = Aucune copie exacte trouvée.
tui-dedupe-approved = Plan approuvé. Appuyez sur c pour valider.
tui-wizard-folders = Choisissez les dossiers à cataloguer.
tui-wizard-devices = Périphériques. Espace exclut les classes réseau et cloud.
tui-wizard-analyze = Quoi analyser. Espace bascule métadonnées seulement.
tui-wizard-archives = Archives. Espace fait défiler off, user, all.
tui-wizard-content = Contenu système et applications. Espace bascule le système. a bascule les applications.
tui-wizard-live = Le catalogue en direct n'est pas encore disponible.
tui-wizard-summary = Résumé. Entrée lance le catalogue.
tui-folder = Dossier :
tui-exclude-network = Exclure les périphériques réseau et cloud
tui-metadata-only = Métadonnées seulement
tui-archives = Archives
tui-archives-later = La lecture des archives arrivera dans une pull request ultérieure.
tui-include-system = Inclure le contenu système
tui-include-app = Inclure le contenu des applications
tui-live-unavailable = Le catalogue en direct n'est pas encore disponible.
tui-summary-run = Entrée lance le catalogue.
tui-progress-files = Fichiers : { $files }
tui-progress-bytes = Octets : { $bytes }
tui-progress-speed = Vitesse : { $speed } o/s
tui-progress-eta = Temps restant : { $seconds } s
tui-progress-eta-unknown = Temps restant : comptage des fichiers…
tui-progress-current = Fichier en cours : { $path }
tui-progress-errors = ! { $count } erreurs
tui-stuck-prompt = Bloqué sur { $device } depuis { $seconds } s. Choisissez :
tui-paused = En pause
tui-catalog-done = Catalogue terminé.
tui-stats-empty = Pas encore de stats. Cataloguez d'abord.
tui-last-key = Dernière touche : { $key }
tui-needs-terminal = L'interface texte a besoin d'un terminal. Lancez une commande, ou démarrez dataman depuis un terminal.
error-tui = L'interface texte a échoué : { $message }

organize-progress = Construction d'un plan d'organisation…
organize-plan = Plan { $id }. Empreinte { $digest }.
organize-totals = { $moves } déplacements, { $left } laissés en place.
organize-move = { $from } -> { $to } (renommé : { $renamed })
organize-unit = Unité : { $path }
organize-left = Laissé en place : { $path }
organize-warning = ! { $message }
organize-symlink = Lien symbolique que le déplacement casserait : { $path }
organize-cross-volume = Certains fichiers sont sur un autre volume. Passez --allow-cross-volume pour les copier, vérifier et retirer.
organize-approve-hint = Approuvez le plan, puis validez-le. Les fichiers restent inchangés jusque-là.
scheme-empty = Aucun schéma à afficher.
scheme-line = { $name }
scheme-show = Schéma { $name }
scheme-folder = Dossier { $name }
scheme-created = Schéma { $name } enregistré.
scheme-valid = Le schéma { $name } est valide.
scheme-suggest-later = Les suggestions de schéma ont besoin d'un serveur de modèle et arriveront plus tard.
error-bad-clash = Style de conflit inconnu { $value }.
tui-organize-title = Organiser
tui-hints-organize = a approuver   c valider   ? aide   Esc retour
tui-organize-folders = Choisissez les dossiers à organiser.
tui-organize-scheme = Schéma. Espace bascule os et topic.
tui-organize-scheme-name = Schéma
tui-organize-clash = Style de conflit. Espace fait défiler les styles.
tui-organize-into = Destination. Laissez vide pour le premier dossier. Espace autorise les autres volumes.
tui-organize-cross = Autoriser la copie vers un autre volume
tui-organize-summary = Résumé. Entrée construit le plan. Les fichiers restent inchangés.
tui-organize-empty = Pas encore de plan d'organisation.
tui-organize-review = { $moves } déplacements, { $left } laissés en place.
