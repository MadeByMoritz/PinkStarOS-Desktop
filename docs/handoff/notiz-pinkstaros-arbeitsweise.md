---
name: pinkstaros-arbeitsweise
description: Wie Moritz beim PinkStarOS-Desktop arbeiten lassen will (Subagenten, kurze Antworten, Sitzungsschutz)
metadata:
  type: feedback
---

Moritz (14.12.2026): Coden über Opus-Subagenten, die Hauptsitzung plant und prüft nur. Antworten kurz, Tokens sparen.
**Why:** Die Hauptsitzung ist teuer.
**How to apply:** Arbeit als klar abgegrenzte Briefings an Agenten (model opus) geben, selbst nur planen, abnehmen, kurz berichten. Repo: ~/claude-work/PinkStarOS-Desktop, Lese-Referenzen in ~/claude-work/ref. Sitzung läuft in tmux über SSH; tty1, tmux und SSH nie anfassen, UI auf VT 7. Platte ist knapp (ca. 9 GB frei), nur ein target/.
