# Messwerte

Gemessen auf einem Laptop mit Intel UHD Graphics (integrierte GPU), 8 Kernen,
7 GB RAM, Release-Build. Der Compositor läuft auf einer eigenen VT mit drei
geöffneten foot-Fenstern.

| Messgröße | Wert | Methode |
|---|---|---|
| Startzeit bis erstes Frame | – | Zeit von Prozessstart bis zum ersten VBlank (Log-Eintrag `first frame presented`) |
| Speicher (RSS) im Leerlauf | – | `VmRSS` aus `/proc/PID/status` |
| CPU im Leerlauf (30 s) | – | Differenz `utime+stime` aus `/proc/PID/stat` über 30 s |
| Weckvorgänge im Leerlauf (30 s) | – | Differenz der Kontextwechsel aus `/proc/PID/status` |

Messskript: `dev/measure.sh`.
