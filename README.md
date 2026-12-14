# PinkStarOS Desktop

Der Desktop von PinkStarOS: Wayland-Compositor, Shell, Login-Manager und
System-Programme, komplett in Rust geschrieben. Basis ist Debian 13.

Das Projekt ist im Aufbau. Architektur, Crate-Wahl und Designsprache stehen in
[docs/DESIGN.md](docs/DESIGN.md), Messwerte in
[docs/PERFORMANCE.md](docs/PERFORMANCE.md).

## Bauen

    cargo build --release

Die Rust-Version ist in `rust-toolchain.toml` festgelegt.

## Lizenz

Eigener Code und eigene Assets stehen unter der Moritz Open License 1.0, siehe
[LICENSE](LICENSE). Die Projekte, auf denen der Desktop aufbaut, nennt
[CREDITS.md](CREDITS.md).
