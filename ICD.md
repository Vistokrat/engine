# Vistokrat engine interface contract

**English** · [Русский](ICD.ru.md)

This revision covers engine `0.1.1+2`, online rules edition `1` and the private bridge used by server `0.2.1`. The client and server may use different engine builds. The server checks its own Rust binary separately from the client's capabilities. The rules edition, engine version, SQLite schema and game revision are independent identifiers. For HTTPS headers, server 0.2.1 and client 0.1.15+32 identify this build as `0.1.1`. The private `room` command requires `+2`.

## Mobile client

[api::dispatch](src/api.rs) takes `directory: String` and `request: String` and returns a JSON string. [Cargo.toml](Cargo.toml) pins `flutter_rust_bridge`. If the signature changes, regenerate both Rust and Dart bindings together. The app supplies a directory from its private storage. The engine opens `preferans.sqlite` itself. Never accept a path from a network player.

Send one JSON object per request, up to 65,536 bytes. This example starts a game in an empty test database. See the [executable example](examples/vistokrat.rs).

```json
{"op":"new","game":"local-demo","token":"start","rev":0,"manual":false,"rules":{"profile":"sochi","target":10},"names":["A","B","C"],"humans":3,"dealer":0}
```

| Command | Contract |
| --- | --- |
| `compatibility` | Returns `{"ok":true,"engine":"0.1.1+2","rules_version":1}` without opening SQLite. The compiled package supplies the engine version. |
| `catalog`, `load`, `replay` | List games, load the current snapshot or verify events. Supply `game` for the last two. |
| `new`, `act`, `bot`, `next` | Change a game using `game`, `token` and `rev`. A `new` request starts at revision 0 and returns revision 1 on creation. For `act`, take `id` from the list of available actions. |
| `record`, `correct`, `import`, `switch`, `close` | With `preview: true` the response includes `preview` and the revision stays unchanged. To commit, send the confirmed action without the preview flag. |
| `table` | Return the authorized human seat's view. Bot seats and mixed offline games cannot be queried. |
| `audit_table` | Check the score sheet and balances without opening the game file. |

`game` and `token` each contain 1 to 64 ASCII letters, digits, hyphens or underscores. If a response is lost, retry the same command with the same token. For a recorded event, the engine returns the current state without scoring it again. It rejects a different command using the same token. If the revision is stale, request `load` and select an action again.

On success, `ok` is `true`. A recorded game action returns `rev` and `state`. On failure, `ok` is `false` and `error` contains a human-readable message. A rejected move leaves the score and event log unchanged. A diagnostic `trace` may still be written. Neither the message nor the call duration identifies a state.

## Server table

[room](src/bin/room.rs) reads one request from stdin up to EOF. Each table’s working directory must contain `.local-table`. The server isolates that directory, authenticates the participant, assigns a seat and passes the vote outcome to the engine. Every private request carries `"engine":"0.1.1+2"` and `"rules_version":1`. The server supplies its own engine version here. Missing or mismatched fields stop the process before any database access.

1. On room creation, send `{"op":"rules","engine":"0.1.1+2","rules_version":1,"target":10}`. The integer target must be in 1–100. The response includes `ok`, `rev`, `engine`, `rules_version` and the canonical Sochi `rules` object. The value `rev: 1` in this reply identifies a successful bridge call. This step creates no game or event.
2. Keep the edition and the complete object with the room. When the last seat fills, send that exact object as `rules` in `new`. Missing fields, additional fields and changed options are rejected. The engine sets the online flag and saves the conditions with the game. The serialized preset omits `no_dummy` when false.
3. Keep the pinned edition on `table`, `act`, `next`, `online_end` and `online_round`. These calls read the saved conditions. Supplying another `rules` object is an error. If the binary cannot handle the original edition, stop the request. Never silently substitute the latest preset.

### Online bot seats

For `new`, put all names in seat order, humans first. Supply `humans` as the number of people, at least one. With two to six seats, provide one level per bot in the same order, for example `"humans":2,"ai_v1":[0,3]` at a four-seat table. Levels range from 0 (beginner) to 3 (expert). Omit `ai_v1` for all-human rooms. Online tables reject peek, manual recording and per-turn timers.

Each `new`, `act` or `next` includes all bot decisions up to the next human decision or the end of the deal. This commits one event and advances the revision once. Do not send a separate `bot` command. When all active hands belong to bots, a deal may finish in that single request. Send `next` only after a completed deal if the pool is still open. Agreement on unplayed tricks is restricted to human-only tables. Ending the game early retains completed deals only.

A successful change returns only `ok` and `rev`. Request state separately using `table`, for example `{"op":"table","engine":"0.1.1+2","rules_version":1,"game":"test","seat":0}`. Before forwarding the response, verify that `state.viewer` matches the participant’s seat. Never broadcast this response to other seats. Keep internal commands, logs, traces and full state on the server.

When game rules reject an action, stdout contains `{"ok":false}`. Invalid input, a wrong directory or an unsupported operation may yield a nonzero exit code. Check the exit code first, then parse JSON and check `ok`. See the [process boundary tests](tests/online_votes.rs).

## Units and compatibility

Seats are zero-based and follow the order of `names`. The [score sheet](src/score.rs) stores `pool`, `mountain` and `whists` in half-point units. `whists[i][j]` records the whists player i writes against player j. One unit of `balances` equals 1/120 of a whist. Keep the values as integers until display.

Preserve the meaning of existing fields, defaults and replay events. For a snapshot schema change, provide a migration and test it against an older database. [service.rs](src/service.rs) rejects incompatible schema versions. When adjusting the network view, test every seat separately. The client and gateway projects test their own integration with the engine.
