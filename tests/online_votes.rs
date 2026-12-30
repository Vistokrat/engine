use preferans_engine::api::dispatch;
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
};

struct Table(PathBuf);

impl Table {
    fn new(name: &str) -> Self {
        let path = PathBuf::from("target").join(format!("online-{name}-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        fs::write(path.join(".local-table"), b"").unwrap();
        Self(path)
    }

    fn send(&self, mut cmd: Value, ok: bool) -> Value {
        cmd["game"] = json!("test");
        let r: Value =
            serde_json::from_str(&dispatch(self.0.to_str().unwrap().into(), cmd.to_string()))
                .unwrap();
        assert_eq!(r["ok"], ok, "{cmd}: {}", r["error"]);
        r
    }

    fn bridge(&self, mut cmd: Value) -> Value {
        if cmd["op"] != "rules" {
            cmd["game"] = json!("test");
        }
        cmd["engine"] = json!(env!("CARGO_PKG_VERSION"));
        cmd["rules_version"] = json!(1);
        let output = self.raw_bridge(cmd);
        assert!(output.status.success(), "{:?}", output.stderr);
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn raw_bridge(&self, cmd: Value) -> std::process::Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_room"))
            .current_dir(&self.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(cmd.to_string().as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    fn reject_bridge(&self, cmd: Value) {
        let output = self.raw_bridge(cmd.clone());
        assert!(!output.status.success(), "Unexpected success for {cmd}");
        assert!(output.stdout.is_empty(), "Unexpected data for {cmd}");
    }

    fn online_start(&self) -> Value {
        let mut cmd = start();
        let pin = self.bridge(json!({"op":"rules","target":20}));
        cmd["rules"] = pin["rules"].clone();
        cmd
    }

    fn start(&self) {
        assert_eq!(self.bridge(self.online_start()), json!({"ok":true,"rev":1}));
    }

    fn load(&self) -> Value {
        self.send(json!({"op":"load"}), true)
    }

    fn act(&self, rev: u64, id: &str) {
        let reply = self.send(
            json!({"op":"act","token":format!("act{rev}"),"rev":rev,"id":id}),
            true,
        );
        assert_eq!(reply["rev"], rev + 1);
    }

    fn reject_unchanged(&self, cmd: Value) {
        let before = self.load();
        self.send(cmd, false);
        let after = self.load();
        assert_eq!(before["rev"], after["rev"]);
        assert_eq!(before["state"], after["state"]);
    }
}

impl Drop for Table {
    fn drop(&mut self) {
        fs::remove_file(self.0.join(".local-table")).unwrap();
        let db = self.0.join("preferans.sqlite");
        if db.exists() {
            fs::remove_file(db).unwrap();
        }
        fs::remove_dir(&self.0).unwrap();
    }
}

fn start() -> Value {
    json!({"op":"new","names":["A","B","C","D","E","F"],"dealer":0,"humans":6,
        "manual":false,"token":"create","rev":0,"rules":{"profile":"sochi","target":20}})
}

#[test]
fn metadata_needs_no_database_and_rules_are_materialized_on_creation() {
    let t = Table::new("capabilities");
    let engine = env!("CARGO_PKG_VERSION");
    let native: Value = serde_json::from_str(&dispatch(
        t.0.to_str().unwrap().into(),
        json!({"op":"compatibility","token":"check"}).to_string(),
    ))
    .unwrap();
    assert_eq!(native, json!({"ok":true,"engine":engine,"rules_version":1}));
    for target in [1, 100] {
        let pin = t.bridge(json!({"op":"rules","target":target}));
        assert_eq!(pin["engine"], engine);
        assert_eq!(pin["rules_version"], 1);
        assert_eq!(pin["rev"], 1);
        assert_eq!(pin["rules"]["profile"], "sochi");
        assert_eq!(pin["rules"]["target"], target);
        assert_eq!(pin["rules"]["book_014"], true);
    }
    for target in [json!(0), json!(101), json!("10"), Value::Null] {
        t.reject_bridge(json!({"op":"rules","target":target,"engine":engine,"rules_version":1}));
    }
    let valid = t.online_start();
    let mut invalid = valid.clone();
    invalid["engine"] = json!(engine);
    invalid["rules_version"] = json!(1);
    invalid["game"] = json!("test");
    invalid["rules"].as_object_mut().unwrap().remove("half");
    t.reject_bridge(invalid.clone());
    invalid["rules"] = valid["rules"].clone();
    invalid["rules"]["half"] = json!(true);
    t.reject_bridge(invalid.clone());
    invalid["rules"] = valid["rules"].clone();
    invalid["rules"]["extra"] = json!(false);
    t.reject_bridge(invalid);
    assert!(!t.0.join("preferans.sqlite").exists());
    assert_eq!(t.bridge(valid.clone()), json!({"ok":true,"rev":1}));
    let state = t.bridge(json!({"op":"table","seat":0}));
    assert_eq!(state["state"]["rules"], valid["rules"]);
}

#[test]
fn mismatched_bridge_refuses_moves_and_views_before_dispatch() {
    let t = Table::new("version");
    t.start();
    let before = t.load();
    let engine = env!("CARGO_PKG_VERSION");
    let command = json!({"op":"act","game":"test","rev":1,"id":"pass",
                         "token":"first","engine":engine,"rules_version":1});
    for key in ["rules_version", "engine"] {
        let mut missing = command.clone();
        missing.as_object_mut().unwrap().remove(key);
        t.reject_bridge(missing);
    }
    for (field, value) in [
        ("engine", json!("0.1.0")),
        ("engine", json!("0.1.1")),
        ("engine", json!("0.1.1+3")),
        ("rules_version", json!(2)),
        ("rules_version", json!("1")),
        ("rules", json!({"target":99})),
    ] {
        let mut invalid = command.clone();
        invalid[field] = value;
        t.reject_bridge(invalid);
    }
    t.reject_bridge(json!({"op":"table","game":"test","seat":0,"engine":engine,"rules_version":2}));
    let after = t.load();
    assert_eq!(after["rev"], before["rev"]);
    assert_eq!(after["state"], before["state"]);
    assert_eq!(t.bridge(command.clone()), json!({"ok":true,"rev":2}));
    assert_eq!(t.bridge(command), json!({"ok":true,"rev":2}));
    assert_eq!(t.send(json!({"op":"replay"}), true)["verified"], 2);
}

#[test]
fn end_during_auction_has_no_unearned_points_or_visible_cards() {
    let t = Table::new("auction");
    t.start();
    t.act(1, "bid:0");
    let old = t.load();
    assert_eq!(
        t.bridge(json!({"op":"online_end","token":"end","rev":2})),
        json!({"ok":true,"rev":3})
    );
    for seat in 0..6 {
        let result = t.bridge(json!({"op":"table","seat":seat}));
        assert_eq!(result["state"]["viewer"], seat);
        assert_eq!(result["state"]["closed"], true);
        assert_eq!(result["state"]["audited"], true);
        assert!(result["state"]["game"].is_null());
        assert_eq!(result["state"]["ledger"], old["state"]["ledger"]);
        assert_eq!(result["state"]["balances"], json!([0, 0, 0, 0, 0, 0]));
    }
    t.reject_unchanged(json!({"op":"next","rev":3,"token":"later"}));
    t.reject_unchanged(json!({"op":"online_end","rev":3,"token":"again"}));
    assert_eq!(t.send(json!({"op":"replay"}), true)["verified"], 3);
}

#[test]
fn one_revision_for_agreed_round_preserves_tricks_and_next_end_keeps_score() {
    let t = Table::new("round");
    t.start();
    let proposal = |rev, seat, tricks: Value| json!({"op":"online_round","token":"settle","rev":rev,"seat":seat,"tricks":tricks});
    t.reject_unchanged(proposal(1, 1, json!([0, 10, 0, 0, 0, 0])));
    for rev in 1..=3 {
        t.act(rev, "pass");
    }
    // The first two tricks include indicators from the kitty. A dealer may
    // already have earned a trick, even though no more may be assigned to them.
    for rev in 4..=9 {
        let state = t.load();
        let g = &state["state"]["game"];
        assert!(g["actions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["id"] != "claim"));
        let card = g["actions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["card"].is_number())
            .unwrap();
        t.act(rev, card["id"].as_str().unwrap());
    }
    let state = t.load();
    let g = &state["state"]["game"];
    let seat = g["actor"].as_u64().unwrap();
    let mut totals: Vec<i32> = serde_json::from_value(g["tricks"].clone()).unwrap();
    assert_eq!(totals.iter().sum::<i32>(), 2);
    totals[1] += 8;
    let offered = t.bridge(json!({"op":"table","seat":seat}));
    assert!(offered["state"]["game"]["actions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["id"] == "claim"));
    t.reject_unchanged(json!({"op":"act","token":"old","rev":10,"id":"claim"}));
    t.reject_unchanged(proposal(9, seat, json!(totals)));
    t.reject_unchanged(proposal(10, 5, json!(totals)));
    t.reject_unchanged(proposal(10, seat, json!([10])));
    t.reject_unchanged(proposal(10, seat, json!([0, 9, 0, 0, 0, 0])));
    t.reject_unchanged(proposal(10, seat, json!([0, 10, 1, 0, 0, 0])));
    t.reject_unchanged(proposal(10, seat, json!([0, 0, 0, 0, 0, 10])));
    let mut wrong = totals.clone();
    wrong[1] -= 1;
    wrong[4] += 1;
    t.reject_unchanged(proposal(10, seat, json!(wrong)));
    let mut reduced: Vec<i32> = serde_json::from_value(g["tricks"].clone()).unwrap();
    let winner = reduced.iter().position(|&n| n > 0).unwrap();
    reduced[winner] -= 1;
    reduced[if winner == 1 { 2 } else { 1 }] += 9;
    t.reject_unchanged(proposal(10, seat, json!(reduced)));
    let approved = proposal(10, seat, json!(totals));
    for _ in 0..2 {
        assert_eq!(t.bridge(approved.clone()), json!({"ok":true,"rev":11}));
    }
    let settled = t.load();
    let s = &settled["state"];
    assert_eq!(s["history"].as_array().unwrap().len(), 1);
    assert_eq!(s["history"][0]["result"]["finish"], "agreed");
    assert_eq!(s["history"][0]["result"]["tricks"], json!(totals));
    assert_eq!(s["deal"], 2);
    assert_eq!(s["closed"], false);
    assert!(s["game"].is_null());
    assert_ne!(s["ledger"], state["state"]["ledger"]);
    t.send(json!({"op":"next","token":"next","rev":11}), true);
    t.act(12, "pass");
    let end = t.send(json!({"op":"online_end","token":"end","rev":13}), true);
    assert_eq!(end["state"]["closed"], true);
    for key in ["history", "ledger", "balances", "dealer", "deal", "total"] {
        assert_eq!(end["state"][key], s[key]);
    }
    assert_eq!(t.send(json!({"op":"replay"}), true)["verified"], 14);
}

#[test]
fn two_seats_only_the_controller_can_claim_the_dummys_lead() {
    let t = Table::new("dummy");
    let mut setup = t.online_start();
    setup["names"] = json!(["A", "B"]);
    setup["humans"] = json!(2);
    assert_eq!(t.bridge(setup), json!({"ok":true,"rev":1}));
    t.act(1, "bid:1");
    t.act(2, "pass");
    t.act(3, "take");
    let full = t.load();
    let hand = &full["state"]["game"]["hand"];
    t.act(4, &format!("discard:{}:{}", hand[0], hand[1]));
    t.act(5, "order:1");
    t.act(6, "whist");
    let current = t.load();
    let g = &current["state"]["game"];
    assert_eq!(g["playing"], 2);
    assert_eq!(g["actor"], 0);
    let mut command = json!({"op":"online_round","token":"agreement","rev":7,
        "seat":2,"tricks":[4,6]});
    t.reject_unchanged(command.clone());
    command["seat"] = json!(0);
    assert_eq!(t.bridge(command), json!({"ok":true,"rev":8}));
    assert_eq!(
        t.load()["state"]["history"][0]["result"]["tricks"],
        json!([4, 6])
    );
    assert_eq!(t.send(json!({"op":"replay"}), true)["verified"], 8);
}

#[test]
fn ending_between_deals_and_refusing_offline_or_undefined_bot_games() {
    let t = Table::new("interval");
    t.start();
    for (i, id) in ["bid:0", "pass", "pass", "take"].iter().enumerate() {
        t.act(i as u64 + 1, id);
    }
    let state = t.load();
    let hand = &state["state"]["game"]["hand"];
    t.act(5, &format!("discard:{}:{}", hand[0], hand[1]));
    for (i, id) in ["order:0", "pass", "pass"].iter().enumerate() {
        t.act(i as u64 + 6, id);
    }
    let old = t.load();
    assert!(old["state"]["game"].is_null());
    let end = t.send(json!({"op":"online_end","token":"end","rev":9}), true);
    assert_eq!(end["state"]["ledger"], old["state"]["ledger"]);
    assert_eq!(end["state"]["closed"], true);
    let local = Table::new("local");
    let mut disallowed = start();
    disallowed["online"] = json!(true);
    disallowed["manual"] = json!(true);
    local.send(disallowed.clone(), false);
    disallowed["manual"] = json!(false);
    disallowed["names"] = json!(["A", "B", "C"]);
    disallowed["humans"] = json!(1);
    local.send(disallowed, false);
    local.send(start(), true);
    local.reject_unchanged(json!({"op":"online_end","token":"end","rev":1}));
    local.reject_unchanged(
        json!({"op":"online_round","token":"round","rev":1,"seat":1,"tricks":[0,10,0,0,0,0]}),
    );
}

#[test]
fn bot_roster_is_explicit_and_never_grants_a_bot_seat() {
    let t = Table::new("roster");
    let mut setup = t.online_start();
    setup["names"] = json!(["A", "B", "Bot"]);
    setup["humans"] = json!(2);
    setup["dealer"] = json!(2);
    for bad in [
        Value::Null,
        json!([]),
        json!([0, 3]),
        json!([4]),
        json!([-1]),
        json!(["1"]),
    ] {
        setup["ai_v1"] = bad;
        assert_eq!(t.bridge(setup.clone()), json!({"ok":false}));
    }
    setup["humans"] = json!(1);
    setup["ai_v1"] = json!([0, 3]);
    for field in ["timed", "allow_peek", "manual"] {
        let mut bad = setup.clone();
        bad[field] = json!(true);
        assert_eq!(t.bridge(bad), json!({"ok":false}));
    }
    setup["humans"] = json!(2);
    setup["ai_v1"] = json!([3]);
    assert_eq!(t.bridge(setup), json!({"ok":true,"rev":1}));
    let first = t.bridge(json!({"op":"table","seat":0}));
    let second = t.bridge(json!({"op":"table","seat":1}));
    let a = &first["state"]["game"];
    let b = &second["state"]["game"];
    assert_eq!(a["actor"], 0);
    assert_eq!(a["hand"].as_array().unwrap().len(), 10);
    assert_eq!(b["hand"].as_array().unwrap().len(), 10);
    assert!(a["hand"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| !b["hand"].as_array().unwrap().contains(c)));
    assert_eq!(b["actions"], json!([]));
    for seat in [2, 3] {
        assert_eq!(
            t.bridge(json!({"op":"table","seat":seat})),
            json!({"ok":false})
        );
    }
    t.reject_unchanged(json!({"op":"bot","token":"fake","rev":1}));
    t.reject_unchanged(json!({"op":"act","token":"fake","id":"claim","rev":1}));
    t.reject_unchanged(
        json!({"op":"online_round","token":"fake","seat":0,"tricks":[10,0,0],"rev":1}),
    );
}

#[test]
fn online_replies_commit_once_and_replay_at_each_table_size() {
    for seats in 2..=6 {
        let t = Table::new(&format!("mixed{seats}"));
        let mut setup = t.online_start();
        let names = setup["names"].as_array_mut().unwrap();
        names.truncate(seats);
        setup["dealer"] = json!(seats - 1);
        setup["humans"] = json!(1);
        setup["ai_v1"] = json!((0..seats - 1).map(|i| (i + seats) % 4).collect::<Vec<_>>());
        assert_eq!(t.bridge(setup), json!({"ok":true,"rev":1}));
        let mut rev = 1;
        let mut view = t.bridge(json!({"op":"table","seat":0}));
        assert_eq!(view["state"]["game"]["actor"], 0);
        t.reject_unchanged(json!({"op":"surrender","token":"resign","rev":1}));
        while !view["state"]["game"].is_null() {
            assert!(rev < 128, "the current deal did not terminate");
            let g = &view["state"]["game"];
            assert_eq!(g["actor"], 0);
            let options = g["actions"].as_array().unwrap();
            assert!(options.iter().all(|a| a["id"] != "claim"));
            let choice = options
                .iter()
                .find(|a| a["id"] == "pass")
                .unwrap_or(&options[0]);
            let cmd = json!({"op":"act","rev":rev,"id":choice["id"],"token":format!("h{rev}")});
            if rev == 1 {
                for _ in 0..2 {
                    assert_eq!(t.bridge(cmd.clone()), json!({"ok":true,"rev":2}));
                }
                t.reject_unchanged(json!({"op":"act","rev":1,"id":choice["id"],"token":"late"}));
            } else {
                assert_eq!(t.send(cmd, true)["rev"], rev + 1);
            }
            rev += 1;
            view = t.send(json!({"op":"table","seat":0}), true);
            assert_eq!(view["rev"], rev);
        }
        let result = t.bridge(json!({"op":"table","seat":0}));
        assert_eq!(result["state"]["humans"], 1);
        assert_eq!(result["state"]["audited"], true);
        assert_eq!(result["state"]["balances"].as_array().unwrap().len(), seats);
        assert_eq!(t.load()["state"]["history"].as_array().unwrap().len(), 1);
        assert_eq!(t.send(json!({"op":"replay"}), true)["verified"], rev);
    }
}

#[test]
fn three_active_bots_play_one_deal_and_stop_for_the_host() {
    let t = Table::new("waiting");
    let mut setup = t.online_start();
    setup["dealer"] = json!(2);
    setup["humans"] = json!(1);
    setup["ai_v1"] = json!([0, 1, 2, 3, 0]);
    for _ in 0..2 {
        assert_eq!(t.bridge(setup.clone()), json!({"ok":true,"rev":1}));
    }
    for rev in 1..=2 {
        let visible = t.bridge(json!({"op":"table","seat":0}));
        assert_eq!(visible["rev"], rev);
        assert!(visible["state"]["game"].is_null());
        assert_eq!(visible["state"]["deal"], rev + 1);
        assert_eq!(t.load()["state"]["history"].as_array().unwrap().len(), rev);
        if rev == 1 {
            assert_eq!(
                t.bridge(json!({"op":"next","rev":1,"token":"next"})),
                json!({"ok":true,"rev":2})
            );
        }
    }
    assert_eq!(t.send(json!({"op":"replay"}), true)["verified"], 2);
}
