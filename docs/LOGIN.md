# Anmeldung und Sperrbildschirm

Der UI-unabhängige Teil von Login-Manager und Sperrbildschirm besteht aus zwei
Crates:

| Crate | Inhalt |
|---|---|
| `crates/pinkstar-auth` | Bibliothek: PAM-Bindung, Konversation als Zustandsautomat, Passwort-Typ, Benutzerliste, Greeter-Protokoll. Genutzt vom Dienst, vom grafischen Greeter, vom Sperrbildschirm und später vom polkit-Agenten |
| `crates/pinkstar-greeterd` | Dienst `pinkstar-greeterd` (läuft als root) und Text-Client `pinkstar-greeter-cli` |

Paketierungsdateien liegen in `packaging/login/` und werden nur dort gepflegt.

## pinkstar-auth

- `pam`: eigene schlanke FFI-Bindung an die System-libpam (`pam_start`,
  `pam_start_confdir`, `pam_authenticate`, `pam_acct_mgmt`, `pam_chauthtok`,
  `pam_setcred`, `pam_open_session`/`pam_close_session`, `pam_putenv`,
  `pam_getenvlist`). Darüber die Traits `PamFactory`/`Pam`/`Converse`.
  `SystemPam` ist die echte Bindung, `MockPam` ein Ersatz mit festen
  Testkonten für Tests und den Testmodus des Dienstes. Die Wartezeit nach
  einem Fehlversuch (fail delay) stellt libpam bzw. der Mock; die Bibliothek
  setzt kein `PAM_FAIL_DELAY` und verkürzt sie nicht.
- `flow::authenticate`: `pam_authenticate`, `pam_acct_mgmt`, bei
  abgelaufenem Passwort `pam_chauthtok(PAM_CHANGE_EXPIRED_AUTHTOK)` (Login)
  oder Annehmen (Entsperren). Fehler werden auf `FailureReason` abgebildet;
  falscher Name und falsches Passwort sind absichtlich nicht unterscheidbar.
- `Transaction`: PAM läuft in einem eigenen Thread, die Konversation kommt
  als Ereignisse heraus (`Prompt`, `Info`, `Error`, `PasswordExpired`,
  `Finished`). Zustände: `Working`, `AwaitingAnswer`, `Finished`;
  `answer` ist nur in `AwaitingAnswer` erlaubt, `cancel` beendet die
  Konversation mit `Cancelled`. Für Sperrbildschirm und polkit-Agent.
- `Secret`: Passwörter und andere Antworten. Speicher wird beim Drop über
  `zeroize` überschrieben, kein `Clone`, `Debug` zeigt `<redacted>`.
  Protokollzeilen liegen in ebenfalls gelöschten Puffern und werden nach dem
  Dekodieren überschrieben. Das Antwortfeld wird als rohes JSON geliehen und
  von `Secret::from_json_literal` direkt in den vorab bemessenen
  Secret-Puffer entschlüsselt, ohne den nie gelöschten Zwischenpuffer von
  serde_json; die übrigen Felder laufen über eine flache Struktur statt
  über getaggte Enums. Zwischen Dienst und Worker reisen Antworten als
  Byte-Array (`secret::bytes`), also ganz ohne Zeichenketten-Escapes.
- `users`: AccountsService auf dem System-D-Bus (`ListCachedUsers`,
  `FindUserByName`, Eigenschaften `UserName`, `RealName`, `IconFile`,
  `Locked`, `SystemAccount`, `SetIconFile`). Ohne AccountsService:
  `getpwent` mit `UID_MIN`/`UID_MAX` aus `/etc/login.defs`, ohne Konten mit
  `nologin`/`false`. Standard-Avatar: FNV-1a (32 bit) über den Benutzernamen
  modulo 8, Index in `AVATARS` (alphabetisch wie `assets/icons/avatars`).
- `protocol`: Typen, Kodierung, `LineReader`, `GreeterClient`.
  `Reply::from_event` bildet `Transaction`-Ereignisse auf dieselben
  Nachrichten ab, sodass Greeter und Sperrbildschirm eine Darstellung teilen.

Features: `pam` (Standard, linkt libpam) und `accounts` (Standard, zbus).
Der grafische Greeter braucht nur das Protokoll und kann beide abschalten.

## Protokoll

Unix-Stream-Socket `/run/pinkstar-greeterd/greeter.sock` (Pfad steht für den
Greeter in `PINKSTAR_GREETER_SOCKET`). Eine JSON-Nachricht pro Zeile, UTF-8,
höchstens 64 KiB, jede mit `"v": 1` und `"type"`.

| Greeter an Dienst | Felder | Antwort |
|---|---|---|
| `hello` | `client` | `hello` (`server`, `test_mode`) |
| `list-users` | | `users` (`name`, `display_name`, `icon`, `avatar`) |
| `list-sessions` | | `sessions` (`id`, `name`, `comment`), `default` |
| `begin` | `user` (leer: PAM fragt) | `prompt`, `info`, `error`, `password-expired`, dann `auth-succeeded` oder `auth-failed` (`reason`, `message`) |
| `answer` | `response` | weiter wie bei `begin` |
| `cancel` | | `ok` |
| `start-session` | `session` (leer: Standard) | `session-starting` |
| `power-off`, `reboot` | | `ok` oder `failed` |

Ablauf: `hello`, `list-users`, `begin`, Prompts beantworten bis
`auth-succeeded`, `start-session`. Danach beendet der Dienst den Greeter
und startet die Sitzung auf derselben VT. `reason` ist eines von
`bad-credentials`, `too-many-attempts`, `account-expired`, `access-denied`,
`password-change-failed`, `cancelled`, `service-unavailable`.

## pinkstar-greeterd

Ablauf:

1. Config `/etc/pinkstaros/greeter.toml` lesen (Beispiel
   `packaging/login/greeter.toml`; jeder Schlüssel einzeln, kaputte Werte
   ergeben Standard plus Warnung, VT 1 wird abgelehnt).
2. Socket anlegen, VT aktivieren, Greeter-Worker starten: PAM-Dienst
   `pinkstar-greeter`, Benutzer `pinkstar-greeter`, Klasse `greeter`, dann
   das Greeter-Kommando (Standard `pinkstar-comp --spawn pinkstar-greeter`).
3. Für jedes `begin` ein eigener Worker mit PAM-Dienst `pinkstar-login`.
   Die Konversation läuft über den Dienst zum Greeter.
4. `start-session`: Greeter beenden (SIGTERM, nach 5 s SIGKILL), dann im
   Worker `initgroups`, `pam_setcred(ESTABLISH)`, `pam_open_session`
   (vorher `XDG_SESSION_TYPE=wayland`, `XDG_SESSION_CLASS`, `XDG_SEAT`,
   `XDG_VTNR` und `PAM_TTY` gesetzt, damit `pam_systemd` die Sitzung bei
   logind anmeldet), Kindprozess mit `setsid`, `setgid`, `setuid`, Umgebung
   aus PAM, Start über die Login-Shell (`$SHELL -l -c 'exec "$@"'`, für
   Nicht-POSIX-Shells `/bin/sh`). Sitzungen kommen aus
   `wayland-sessions/*.desktop` (`DesktopNames` ergibt
   `XDG_CURRENT_DESKTOP`), Standard ist `pinkstar-session`.
5. Sitzungsende: `pam_close_session`, `pam_setcred(DELETE)`, `pam_end`,
   Greeter neu starten.

Greeter-Absturz: Neustart nach 1, 2, 4, 8 s. Nach fünf Fehlschlägen in
Folge (ein Lauf über 30 s setzt den Zähler zurück) startet der Dienst über
systemd `getty@ttyN.service`; die Unit kollidiert damit, systemd beendet den
Dienst und die VT bekommt einen Text-Login. Stürzt der Dienst selbst ab oder
fehlt der Greeter-Benutzer, greift `OnFailure=getty@tty7.service`. tty1 wird
nie belegt.

Herunterfahren und Neustart nur auf Anfrage des Greeters über
`org.freedesktop.login1.Manager.PowerOff`/`Reboot`, nicht während eine
Benutzersitzung läuft.

## Sicherheit

- Als root läuft nur, was es muss: der Dienst (Socket, VT-ioctl, Worker
  starten, logind/systemd-Aufrufe) und je Anmeldung ein Worker. Der Worker
  ist ein eigener Prozess, weil `pam_systemd` den aufrufenden Prozess zum
  Sitzungsleiter macht; im Dienst selbst würde das den Dienst in die
  Benutzersitzung verschieben. Ein Worker bedient genau einen Benutzer.
- Der Greeter (Compositor und Oberfläche) läuft als `pinkstar-greeter` ohne
  Passwort, ohne Shell und ohne Gruppen; Geräte bekommt er über logind.
- Socket: Verzeichnis `root:pinkstar-greeter 0750`, Socket `0660`; jede
  Verbindung wird zusätzlich per `SO_PEERCRED` geprüft, nur die UID von
  `pinkstar-greeter` wird angenommen. Nur ein Greeter gleichzeitig.
  Zeilen über 64 KiB oder ungültiges JSON trennen die Verbindung. Schreiben
  an den Greeter hat ein Zeitlimit, ein hängender Greeter blockiert den
  Dienst nicht. Höchstens vier abgebrochene Anmeldungen dürfen gleichzeitig
  noch ihre Wartezeit absitzen.
- Rechteabgabe im Kind: `setgid` vor `setuid`, danach wird geprüft, dass
  `setuid(0)` scheitert. Konten mit `nologin`-Shell bekommen keine Sitzung.
- Passwörter werden nie geloggt; Logs nennen nur Benutzer, Grund und
  PAM-Fehlertext.
- Die Unit hat keine Sandbox-Optionen, weil Benutzersitzungen sie erben
  würden.
- Testmodus (`--test-mode --socket PFAD`): Mock-Konten `alice`/`alice`,
  `bob`/`bob` (abgelaufen), `carol` (gesperrt), keine VT, kein Greeter,
  keine Rechteänderung, Power-Anfragen werden nur geloggt. Er verweigert den
  Start als root; der normale Modus verlangt root und erlaubt kein
  `--socket`.

## Paketierung (`packaging/login/`)

| Datei | Ziel |
|---|---|
| `pinkstar-greeterd.service` | `/usr/lib/systemd/system/` (kein `display-manager.service`-Alias) |
| `pam.d/pinkstar-login`, `pam.d/pinkstar-greeter` | `/etc/pam.d/` |
| `sysusers.d/pinkstar-greeter.conf` | `/usr/lib/sysusers.d/` |
| `tmpfiles.d/pinkstar-greeter.conf` | `/usr/lib/tmpfiles.d/` |
| `greeter.toml` | `/etc/pinkstaros/greeter.toml` |

Binärdatei `pinkstar-greeterd` nach `/usr/sbin/`. Ändert man die VT, müssen
die `getty@tty7`-Verweise der Unit per Drop-in folgen.

## Testen

    cargo test -p pinkstar-auth -p pinkstar-greeterd

Die PAM-Tests nutzen eigene Dienstdateien in einem temporären Verzeichnis
(`pam_start_confdir`) mit `pam_permit`, `pam_deny`, `pam_echo` und
`pam_exec`, kein echtes Konto. Von Hand:

    pinkstar-greeterd --test-mode --socket /tmp/g.sock &
    pinkstar-greeter-cli --socket /tmp/g.sock users
    pinkstar-greeter-cli --socket /tmp/g.sock login alice

Nicht automatisch geprüft (braucht root und eine echte VT): Start als root,
VT-Wechsel, `pam_systemd`-Registrierung, `initgroups`/`setuid`, Start des
Compositors als Greeter, Text-Login-Rückfall über systemd, logind-Power,
AccountsService-Schreibzugriff (`SetIconFile`).
