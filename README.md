![Vistokrat · Preferans engine](docs/cover.svg)

# Vistokrat · Preferans engine

**English** · [Русский](README.ru.md) &nbsp; / &nbsp; `v0.1.1+2` · [Workspace](https://github.com/Vistokrat/workspace) · [Checks](.github/workflows/engine.yml)

The engine deals cards, checks moves, plays the bots’ hands and calculates the score. You can run it on a computer without a phone, Flutter, Go or Docker.

```sh
cargo run --locked --example vistokrat
```

The example plays one Sochi deal, starts the next deal and tries to play a card during bidding. It succeeds if the engine rejects the move, preserves both state and score, and verifies the replay. The database is temporary and lives under `target/`.

| Task | Where to start |
| --- | --- |
| Install dependencies, build and test | [Installation guide](HOWTOINSTALL.md) |
| Connect a client or server | [Interface contract](ICD.md) |
| Check versions and changes | [Cargo.toml](Cargo.toml), [changelog](CHANGELOG.md) |
| Change bidding, trick play or bot decisions | [src/game](src/game), [src/game.rs](src/game.rs) |
| Check scoring and tests | [src/score.rs](src/score.rs), [src/score](src/score), [settlement matrix](tests/settlement_matrix.rs) |
| Investigate saved games, disputed moves or practice sessions | [src/service.rs](src/service.rs), [src/session.rs](src/session.rs), [src/service/study.rs](src/service/study.rs) |

## Extending the engine

Keep each rule close to examples of its use. For a new variant, first check whether the existing [Rules](src/model.rs) parameters can express it. When a score changes, test each recipient individually. For a new command, test success, rejection without a state change and replay of an older game. Keep the client and server as callers of the engine.

`package.version` determines the engine version. Tags follow the pattern `v0.1.1+2`. The client and server have independent versions. For changes to an external format, update the ICD and changelog, then test both consumers against the new engine before updating their dependency.

[GitHub Actions](.github/workflows/engine.yml) runs checks on pushes and pull requests. A manual run also builds a Linux x86_64 archive. Download it from the run’s artifacts. The workflow does not deploy it.

## Updating documentation

Update both languages in the same commit. Keep commands identical and link to documents in the reader’s language. CI checks that the required pairs are present.

## License

Source code is licensed under the [GNU Affero General Public License v3.0](LICENSE) (`AGPL-3.0-only`).
