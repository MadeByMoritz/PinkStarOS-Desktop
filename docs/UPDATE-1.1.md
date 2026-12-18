# Orbit 1.1.0 auf Debian 13 (amd64)

Das Release enthält die vollständige Paketserie. Für ein Upgrade von den lokalen Zusatzpaketen 1.0.1 und 1.0.2 zuerst alle Arbeiten speichern und das Zusatzpaket entfernen. Damit gibt dpkg die sieben umgeleiteten Programme wieder frei.

```sh
sudo apt remove orbit-local-desktop
```

Diesen Schritt bei einer Neuinstallation oder bei einer unveränderten Installation von 1.0.0 überspringen. Alle Debian-Pakete und SHA256SUMS aus dem Release in einen eigenen leeren Ordner laden. Dort ausführen.

```sh
sha256sum -c SHA256SUMS && sudo apt install ./*.deb
```

Für den farbigen Bash-Prompt nach einem Benutzerwechsel in Komet den systemweiten Hook aktivieren. Das Skript sichert /etc/bash.bashrc vor der ersten Änderung. Mit dem Argument `remove` lässt sich die Integration später entfernen.

```sh
sudo sh /usr/share/orbit/komet/install-su.sh install
```

Anschließend neu anmelden. Die persönlichen Einstellungen bleiben im bisherigen Konfigurationsordner. Die Tastenbelegung lässt sich unter **Tastatur und Tastenkürzel → Layout anpassen** ändern. Für die japanische Taste 半角 / 全角 die Taste auswählen und **Deaktivieren → Zuweisen** oder beispielsweise **F13 → Zuweisen** wählen. Über **Standard → Zuweisen** wird die ursprüngliche Belegung wiederhergestellt.
