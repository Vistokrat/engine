# Engine changelog

**English** · [Русский](CHANGELOG.ru.md)

## 0.1.1

* The mobile bridge reports its compiled engine version and online rules edition without opening SQLite.
* Server `0.2.0` can request complete Sochi conditions with `rules` before dealing. Every private call to `room` now requires the engine build and rules edition. Upgrade the server and its Rust executable together.
* The scoring algorithms and local save format are unchanged.

## 0.1.0

First standalone source release of the Vistokrat engine. The `v0.1.0` tag matches the `preferans_engine` package version.

* Preserved all five rule sets, scoring, bots and replay from SQLite.
* Documented calls from Flutter and communication with the server through a separate `room` process.
* Added a local debugging example and GitHub Actions checks with a manual Linux x86_64 build.

Splitting the engine into its own repository preserves both saved-game formats and scoring rules.
