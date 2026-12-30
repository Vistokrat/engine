# Running the Vistokrat engine

**English** · [Русский](HOWTOINSTALL.ru.md)

Install stable Rust with Cargo and a C compiler for the bundled SQLite library. On Windows, use MSVC with the C++ components and Windows SDK. On Ubuntu, install `build-essential` and [Rust](https://www.rust-lang.org/tools/install). Two additional test files use Python 3 and its standard library.

## First run

Pair this engine (`0.1.1+2`) with server `0.2.1`. Verify that the server’s `engine.rev` specifies `v0.1.1+2`. Rebuild both the server image and its `room` executable together. The [interface contract](ICD.md) explains how the server pins each room’s conditions. Test the bridge with `cargo test --locked --offline --test online_votes` after fetching dependencies.

To roll back, restore server `v0.2.0` together with engine `v0.1.1`. Finish active games before stopping the server. To reproduce the earlier client, use its matching `v0.1.15+31` tag in a separate checkout.

Run these commands from the directory containing [Cargo.toml](Cargo.toml). The first dependency download needs an internet connection.

```sh
cargo fetch --locked
cargo test --locked --offline
cargo run --locked --offline --example vistokrat
python -B -m unittest -v tests/test_math.py tests/test_practice.py
```

On Linux, use `python3` if `python` is unavailable. Keep Cargo’s default local `target/` directory for the tests. If `CARGO_TARGET_DIR` points elsewhere, create an empty `target/` at the engine root for temporary test databases.

* A successful example ends with `Rejected illegal move | state and score unchanged | replay OK`.
* `tests/test_math.py` calls `rustc` on `src/math.rs`. The test resolves the engine directory from its own location. The temporary executable uses `.exe` as a filename suffix on all platforms.
* `tests/test_practice.py` runs `cargo test --locked --offline --test practice`, covering incorrect decisions and event log recovery.
* Run the longer bot strength benchmark separately with `cargo test --release --locked matched_deals -- --ignored --nocapture`. The usual test summary lists it as ignored.

## Build targets

| Goal | Command | Result |
| --- | --- | --- |
| Native client tests on Windows | `cargo build --locked --lib` | `target/debug/preferans_engine.dll` |
| Linux x86_64 on an x86_64 host | `cargo build --release --locked --lib --bin room --bin inspect` | `target/release/libpreferans_engine.so`, `room`, `inspect` |
| Debug a single scenario | `cargo test --locked --test online_votes` | Runs the actual `room` process with temporary tables |

For Android, install the SDK, NDK, `cargo-ndk` and the Rust target platforms. Follow the `mobile` repository instructions for the target architecture. The library produced by GitHub Actions targets Linux. The Docker build in the adjacent `server` repository uses `engine` sources.

## Diagnostics

Open `examples/vistokrat.rs` in the debugger. Set a breakpoint on the `service::execute` call in `src/api.rs`. To inspect an existing test database, run `cargo run --locked --bin inspect -- path/to/preferans.sqlite`. Append a game ID to check replay. The utility opens the existing database read-only. Keep databases and diagnostic output out of Git.
