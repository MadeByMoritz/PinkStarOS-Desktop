# Ergänzungen zum Auftrag filesapp.md (Fortsetzung)

Worktree ~/claude-work/wt-filesapp existiert; Stand ist gepusht (zuletzt "Name the desktop entry Dateimanager and format the view"). git log lesen, bauen, Auftrag Punkt für Punkt gegen den Code abgleichen, Fehlendes bauen.
1. .desktop `pinkstaros-files.desktop` (MimeType inode/directory, Categories System;FileManager;, Name=Dateimanager) unter packaging/files/; dev/show.sh schreibt die .desktop-Dateien unserer Programme mit absolutem Exec-Pfad nach ~/.local/share/applications/ (nur Präfix pinkstaros-), damit Startmenü und Orte unseren Dateimanager öffnen.
2. Echte Eingaben im Headless-Compositor testen: `pinkstarctl inject-pointer <x> <y> [left|right|middle | scroll <n>]`, `inject-key`.
3. Sichtbare Texte deutsch, neutral ohne Sie/Du, an einer Stelle gesammelt (Sprachumschaltung kommt als crates/pinkstar-i18n).
4. Auswahl in Listen dezent (dunkles Highlight mit Pink-Tönung und pinkem Rand), nicht vollflächig pink; nutzen, was das Kit bietet.
