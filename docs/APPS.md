# Programm-Kerne

Die kleinen Programme des Desktops (Systemmonitor, Rechner, Bildbetrachter)
und die Hintergrunddienste für Portale und polkit bestehen aus einem
UI-unabhängigen Kern in einer Bibliothek. Die Oberflächen kommen später über
das Widget-Kit und rufen nur die hier beschriebenen Schnittstellen auf.

## Systemmonitor (`pinkstar-sysmon`)

Zweck: Prozesse, CPU, Speicher, Datenträger, Netz und Sensoren aus den
stabilen Kernel-Schnittstellen `/proc` und `/sys`.

API:

- `Sampler::new()` bzw. `Sampler::with_roots(proc, sys)` für Fixture-Bäume.
  `sample()` oder `sample_sections(Sections)` liest einmal und liefert
  `&Snapshot`; Raten und Auslastung entstehen aus der Differenz zum vorigen
  Aufruf. Es gibt keinen Timer und zwischen zwei Aufrufen wird nichts
  gelesen. `Sections::PROCESSES` und `Sections::RESOURCES` decken die
  beiden üblichen Seiten ab; abgeschaltete Teile behalten ihren alten Wert.
- `Snapshot`: `cpu`, `cores`, `core_mhz`, `memory` (genutzt = gesamt minus
  `MemAvailable`), `load`, `uptime`, `processes` (nach PID sortiert),
  `disks` (statvfs über `/proc/self/mountinfo`, Pseudo-Dateisysteme,
  squashfs und Netzlaufwerke ausgefiltert, ein Eintrag pro Gerät),
  `disk_io` (ganze Geräte aus `/proc/diskstats`), `network`
  (`/proc/net/dev`), `sensors` (hwmon: Temperaturen mit Schwellen, Lüfter),
  `gpus` (nur `gpu_busy_percent` von amdgpu, die einzige stabile
  sysfs-Datei dafür; andere Treiber fehlen bewusst), `cost`.
- `Process`: PID, Eltern, Name, Kommandozeile, `program()`, Zustand, UID,
  Threads, nice, CPU-Anteil (100 = ein Kern), CPU-Zeit, RSS, I/O-Raten
  (`None` bei fremden Prozessen ohne Rechte), `group` aus der cgroup
  (`App { app_id }`, `Service`, `Session`, `Kernel`, `Other`).
- `view::sorted_indices`, `view::tree` (Baum in Anzeigereihenfolge, Treffer
  eines Filters samt Vorfahren), `view::groups` (Summen je App/Dienst),
  `view::Filter`, `view::SortSpec`.
- `AppResolver::new(&AppIndex)`: Prozess zu Name und Icon über die App-ID
  der systemd-Unit, sonst über `Exec`/`TryExec`, sonst über
  `StartupWMClass`.
- `control::send_signal(pid, Signal::{Terminate, Kill, Stop, Continue})`,
  `control::set_nice`, `control::nice`; Fehler `PermissionDenied`,
  `NoSuchProcess` mit verständlichem Text.
- `History<T>`: Ringpuffer fester Länge für Diagramme.
- `raise_fd_limit()`: hebt das weiche Limit offener Dateien an, damit alle
  Prozesse ihre Deskriptoren behalten können.

Effizienz: Die `stat`- und `io`-Dateien jedes Prozesses bleiben geöffnet und
werden pro Abtastung mit einem einzigen `pread` neu gelesen (der Kernel
erzeugt sie bei jedem Lesen ab Offset 0 neu). Der Deskriptor hängt am
Prozess, nicht an der PID; eine wiederverwendete PID wird über die
Startzeit erkannt. Wie viele Deskriptoren offen bleiben, richtet sich nach
dem weichen `RLIMIT_NOFILE`. `status`, `cmdline` und `cgroup` werden nur
bei neuen Prozessen oder nach `exec` (Namenswechsel) gelesen. Puffer,
Prozesseinträge und deren Zeichenketten werden wiederverwendet.

Was die Oberfläche tun muss: einen Timer (etwa 1 s) betreiben und
`sample_sections` mit den Teilen der sichtbaren Seite aufrufen, am besten
in einem Worker-Thread (der `Sampler` ist `Send`), weil manche
Sensortreiber langsam antworten; `AppResolver` einmal bauen und bei
Änderungen des App-Index neu; Spalten über `view` sortieren; Fehler von
`control` anzeigen.

Messwerte (Release, ThinkPad mit 8 Threads unter Last durch parallele
Builds, `cargo run --release -p pinkstar-sysmon --example sysmon-bench --
--spawn 260`): Prozessseite (CPU, Speicher, 515 Prozesse samt I/O) im
Median 3,3 ms Wand- und Thread-CPU-Zeit; CPU-Teil 0,2 ms, Speicher
0,04 ms, Datenträger 0,15 ms, Netz 0,08 ms. Sensoren: 17 Fühler 32 ms
Wandzeit bei 1,3 ms CPU-Zeit, die Wartezeit steckt in den Treibern
(Embedded Controller, ACPI); daher der Worker-Thread.
