---
name: pinkstaros-netz-standards
description: Standard-DNS- und Zeitserver, die PinkStarOS ausliefern soll
metadata:
  type: project
---

Moritz (15.12.2026): PinkStarOS nutzt als Standard-DNS dns.moritzlabs.de (1.dns.frankfurt.moritzlabs.de, 2.dns.amsterdam.moritzlabs.de), als Zeitserver 1.ntp.moritzlabs.de und 2.ntp.moritzlabs.de (Pool ntp.moritzlabs.de), NTS über nts.moritzlabs.de.
**Why:** Eigene Infrastruktur von Moritz (MoritzLabs).
**How to apply:** Beim Paketieren (Metapaket pinkstaros-desktop bzw. eigenes Konfig-Paket) als Drop-in-Konfiguration ausliefern, nicht hart in Code. NTS braucht chrony, systemd-timesyncd kann kein NTS. Siehe [[pinkstaros-arbeitsweise]].
