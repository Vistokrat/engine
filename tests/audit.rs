use preferans_engine::api::dispatch;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::{fs, path::Path};

struct Table {
    dir: String,
    rev: i64,
    timed: bool,
}

impl Drop for Table {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.dir).unwrap();
    }
}

impl Table {
    fn new(name: &str, profile: &str, manual: bool, timed: bool, solo: bool) -> Self {
        let root = std::env::current_dir().unwrap().join("target");
        fs::create_dir_all(&root).unwrap();
        let dir = root.join(format!("{}-{}", name, std::process::id()));
        fs::create_dir(&dir).unwrap();
        let mut table = Table {
            dir: dir.to_str().unwrap().to_string(),
            rev: 0,
            timed,
        };
        table.send(
            json!({"op":"new","names":["A","B","C"],"dealer":2,
            "humans":if solo {1} else {3}, "manual":manual, "timed":timed,
            "rules":{"profile":profile,"blind":solo}}),
            true,
        );
        table
    }

    fn send(&mut self, mut v: Value, accept: bool) -> Value {
        v["game"] = json!("synthetic");
        v["rev"] = json!(self.rev);
        v["token"] = json!(format!("cmd-{}-{}", self.rev, accept));
        let out: Value = serde_json::from_str(&dispatch(self.dir.clone(), v.to_string())).unwrap();
        assert_eq!(out["ok"], accept, "command {v} unexpected reply {out}");
        if accept {
            assert_eq!(out["rev"], self.rev + 1);
            self.rev += 1;
        }
        out["state"].clone()
    }

    fn act(&mut self, id: &str) -> Value {
        let mut v = json!({"op":"act","id":id});
        if self.timed {
            v["elapsed_ms"] = json!(0);
        }
        self.send(v, true)
    }

    fn load(&self) -> Value {
        let res: Value = serde_json::from_str(&dispatch(
            self.dir.clone(),
            json!({"op":"load","game":"synthetic"}).to_string(),
        ))
        .unwrap();
        assert_eq!(res["ok"], true);
        assert_eq!(res["rev"], self.rev);
        res["state"].clone()
    }

    fn offer(&mut self) -> Value {
        self.act("claim");
        for _ in 0..10 {
            self.act("give:0");
        }
        let s = self.load();
        assert_eq!(s["game"]["phase"], "vote");
        assert_eq!(s["game"]["proposed"], json!([10, 0, 0]));
        s
    }
}

#[test]
fn expired_partial_claim_is_cancelled_once() {
    let mut t = Table::new("partial", "rostov", false, true, false);
    for _ in 0..3 {
        t.act("pass");
    }
    let initial = t.load();
    t.act("claim");
    t.act("give:0");
    let rev = t.rev;
    let mut timeout = json!({"op":"timeout","elapsed_ms":320000});
    t.send(timeout.clone(), true);
    assert_eq!(t.load()["game"], initial["game"]);
    timeout["game"] = json!("synthetic");
    timeout["rev"] = json!(rev);
    timeout["token"] = json!(format!("cmd-{rev}-true"));
    let repeat: Value =
        serde_json::from_str(&dispatch(t.dir.clone(), timeout.to_string())).unwrap();
    assert_eq!(repeat["ok"], true);
    assert_eq!(repeat["rev"], t.rev);
    assert_eq!(t.load()["history"], initial["history"]);
    t.replay();
}

#[test]
fn expired_human_cannot_consent() {
    let mut t = Table::new("timed", "rostov", false, true, false);
    for _ in 0..3 {
        t.act("pass");
    }
    let initial = t.load();
    let vote = t.offer();
    t.send(json!({"op":"timeout","elapsed_ms":319999}), false);
    assert_eq!(t.load(), vote);
    let cancel = t.act("cancel");
    assert_eq!(cancel["game"], initial["game"]);
    assert_eq!(cancel["ledger"], initial["ledger"]);
    for seat in 0..3 {
        t.offer();
        for _ in 0..seat {
            t.act("agree");
        }
        assert_eq!(t.load()["game"]["actor"], seat);
        let cmd = if seat == 1 {
            json!({"op":"act","id":"agree","elapsed_ms":320000})
        } else {
            json!({"op":"timeout","elapsed_ms":320000})
        };
        t.send(cmd, true);
        let after = t.load();
        assert_eq!(after["game"], initial["game"]);
        assert_eq!(after["ledger"], initial["ledger"]);
        assert_eq!(after["history"], initial["history"]);
    }
    t.offer();
    for _ in 0..3 {
        t.act("agree");
    }
    assert_eq!(t.load()["history"][0]["result"]["finish"], "agreed");
    t.replay();
}

impl Table {
    fn replay(&self) {
        let reply: Value = serde_json::from_str(&dispatch(
            self.dir.clone(),
            json!({"op":"replay","game":"synthetic"}).to_string(),
        ))
        .unwrap();
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["verified"], self.rev);
    }

    fn between_deals(&self) -> bool {
        let value: Value = serde_json::from_str(&dispatch(
            self.dir.clone(),
            json!({"op":"catalog"}).to_string(),
        ))
        .unwrap();
        assert_eq!(value["games"][0]["id"], "synthetic");
        value["games"][0]["between_deals"].as_bool().unwrap()
    }

    fn db(&self) -> Connection {
        Connection::open(Path::new(&self.dir).join("preferans.sqlite")).unwrap()
    }

    // Reconstruct a synthetic pre-fix snapshot with the original field order
    // so the actual replay endpoint must verify every intermediate digest.
    fn historical_event(&self, before: &str, after: &str, last: bool) {
        let db = self.db();
        let raw: String = db
            .query_row("SELECT snapshot FROM games", [], |row| row.get(0))
            .unwrap();
        assert!(raw.contains(before));
        let snapshot = raw.replace(before, after);
        let digest = blake3::hash(snapshot.as_bytes()).to_hex().to_string();
        db.execute(
            "UPDATE events SET command=json_remove(replace(command,?1,?2),'$.canonical_bid'),
             digest=?3 WHERE rev=?4",
            params![before, after, digest, self.rev],
        )
        .unwrap();
        if last {
            db.execute(
                "UPDATE games SET snapshot=?1, checksum=?2",
                params![snapshot, digest],
            )
            .unwrap();
        }
    }

    fn concede(&mut self) {
        self.act("bid:1");
        self.act("pass");
        self.act("pass");
        let exchange = self.act("take");
        let hand = &exchange["game"]["hand"];
        self.act(&format!("discard:{}:{}", hand[0], hand[1]));
        self.act("order:1");
        self.act("pass");
        self.act("pass");
        assert!(self.load()["game"].is_null());
    }
}

#[test]
fn catalog_flags_only_open_digital_tables_waiting_for_a_deal() {
    let m = Table::new("waiting-manual", "sochi", true, false, false);
    assert!(!m.between_deals());
    let mut t = Table::new("waiting-digital", "sochi", false, false, false);
    assert!(!t.between_deals());
    t.concede();
    assert!(t.between_deals());
    t.send(json!({"op":"close"}), true);
    assert!(!t.between_deals());
}

#[test]
fn contradictory_manual_score() {
    let mut t = Table::new("manual", "sochi", true, false, false);
    for seat in 0..3 {
        t.send(
            json!({"op":"event","event":{"type":"bid","label":"Пас","seat":seat}}),
            true,
        );
    }
    let before = t.load();
    let mut record = json!({"op":"record","penalties":[0,0,0],
        "row":{"kind":"play","level":6,"suit":3,"declarer":0,"whist":[1,2],
               "tricks":[6,2,3],"finish":"played","multiplier":1}});
    t.send(record.clone(), false);
    assert_eq!(t.load(), before);
    record["row"]["tricks"] = json!([6, 2, 2]);
    let mut preview = record.clone();
    preview["preview"] = json!(true);
    t.send(preview, false);
    t.send(record.clone(), false);
    assert_eq!(t.load(), before);
    let valid = json!({"op":"record","penalties":[0,0,0],
        "row":{"kind":"pass","finish":"played","tricks":[6,2,2],"multiplier":1}});
    t.send(valid, true);
    let after = t.load();
    record["op"] = json!("correct");
    record["index"] = json!(0);
    t.send(record, false);
    assert_eq!(t.load(), after);
    t.replay();
}

#[test]
fn manual_bids_never_descend_or_hold_out_of_turn() {
    for (i, first) in ["9 пики", "9 ♠", "9♠", "9 spades"].iter().enumerate() {
        let mut t = Table::new(&format!("lower-{i}"), "sochi", true, false, false);
        let bid = |seat: usize, label: &str| json!({"op":"event","event":{"type":"bid","label":label,"seat":seat}});
        t.send(bid(0, "Здесь"), false);
        t.send(bid(0, first), true);
        let before = t.load();
        for label in ["6 пики", "6♠", "8 БК", "Мизер", "9 пики", "Здесь"] {
            t.send(bid(1, label), false);
            assert_eq!(t.load(), before);
        }
        t.send(bid(1, "9 трефы"), true);
        t.send(bid(2, "Пас"), true);
        t.send(bid(0, "Здесь"), true);
        t.send(bid(1, "Здесь"), false);
        t.send(bid(1, "Пас"), true);
        t.replay();
    }
}

#[test]
fn reserved_bid_labels_remain_actions_across_reload() {
    let bid = |seat: usize, label: &str| {
        json!({"op":"event","event":{"type":"bid","label":label,"seat":seat}})
    };
    for (i, (pass, expected)) in [
        ("пас", "Пас"),
        ("  ПаС  ", "Пас"),
        ("Пас втёмную", "Пас втёмную"),
        ("  пас   втемную ", "Пас втёмную"),
        ("Blind pass", "Пас втёмную"),
    ].iter().enumerate() {
        let mut t = Table::new(&format!("reserved-{i}"), "sochi", true, false, false);
        for hold in ["здесь", "  ЗдЕсЬ  ", "hold", "Здесь · 9 пики"] {
            t.send(bid(0, hold), false);
        }
        t.send(bid(0, "9♠"), true);
        t.send(bid(1, pass), true);
        t.send(bid(2, "Пас"), true);
        let before = t.load();
        assert_eq!(before["draft"][1]["label"], *expected);
        t.send(bid(0, "10"), false);
        let mut row = json!({"op":"record","penalties":[0,0,0],
            "row":{"kind":"play","declarer":0,"level":6,"suit":0,
                   "tricks":[0,0,0],"finish":"conceded","multiplier":1}});
        t.send(row.clone(), false);
        assert_eq!(t.load(), before);
        row["row"]["level"] = json!(9);
        t.send(row, true);
        t.replay();
    }
    let mut t = Table::new("held-alias", "sochi", true, false, false);
    t.send(bid(0, "6♣"), true);
    t.send(bid(1, "7 БК"), true);
    t.send(bid(2, "  пас   втёмную "), true);
    t.send(bid(0, "здесь · 6 трефы"), false);
    t.send(bid(0, " здесь "), true);
    assert_eq!(t.load()["draft"][3]["label"], "Здесь");
    t.send(bid(1, "пас"), true);
    t.replay();
}

#[test]
fn legacy_lowercase_pass_replays_verbatim_but_counts_on_new_edits() {
    let mut t = Table::new("mixed-pass", "sochi", true, false, false);
    let bid = |seat: usize, label: &str| {
        json!({"op":"event","event":{"type":"bid","label":label,"seat":seat}})
    };
    t.send(bid(0, "9♠"), true);
    t.send(bid(1, "Отметка"), true);
    t.historical_event("Отметка", "пас", true);
    t.replay();
    assert_eq!(t.load()["draft"][1]["label"], "пас");
    t.send(bid(2, "  паС  "), true);
    t.replay();
    let before = t.load();
    assert_eq!(before["draft"][2]["label"], "Пас");
    let stored: String = t.db().query_row(
        "SELECT json_extract(command,'$.event.label') FROM events WHERE rev=?1",
        [t.rev], |r| r.get(0),
    ).unwrap();
    assert_eq!(stored, "Пас");
    let mut row = json!({"op":"record","penalties":[0,0,0],
        "row":{"kind":"play","declarer":0,"level":6,"suit":0,
               "tricks":[0,0,0],"finish":"conceded","multiplier":1}});
    t.send(row.clone(), false);
    assert_eq!(t.load(), before);
    row["row"]["level"] = json!(9);
    t.send(row, true);
    t.replay();
}

#[test]
fn manual_no_kitty_binds_both_profile_and_result() {
    let bid = |seat: usize, label: &str| {
        json!({"op":"event","event":{"type":"bid","label":label,"seat":seat}})
    };
    let mut s = Table::new("no-kitty-off", "sochi", true, false, false);
    let initial = s.load();
    for bad in ["9♠ без прикупа", " 9  пики  БЕЗ   ПРИКУПА ", "Мизер без прикупа"] {
        s.send(bid(0, bad), false);
        assert_eq!(s.load(), initial);
    }
    s.replay();
    for profile in ["nk", "gdansk"] {
        let mut t = Table::new(&format!("no-kitty-{profile}"), profile, true, false, false);
        for (seat, label) in [(0, "Мизер"), (1, "9♠"), (2, "Пас"),
            (0, "Мизер без прикупа"), (1, "9♠ без прикупа"), (0, "Пас")] {
            t.send(bid(seat, label), true);
        }
        let before = t.load();
        let mut row = json!({"op":"record","penalties":[0,0,0],
            "row":{"kind":"play","declarer":1,"level":9,"suit":0,"no_kitty":false,
                   "tricks":[0,0,0],"finish":"conceded","multiplier":1}});
        for preview in [true, false] {
            row["preview"] = json!(preview);
            t.send(row.clone(), false);
            assert_eq!(t.load(), before);
        }
        row["row"]["no_kitty"] = json!(true);
        t.send(row.clone(), true);
        let after = t.load();
        row["op"] = json!("correct");
        row["index"] = json!(0);
        row["row"]["no_kitty"] = json!(false);
        t.send(row, false);
        assert_eq!(t.load(), after);
        t.replay();
    }
}

#[test]
fn legacy_lower_bid_replays_but_cannot_be_recorded_or_corrected() {
    for correct in [false, true] {
        let mut t = Table::new(
            &format!("old-auction-{correct}"),
            "sochi",
            true,
            false,
            false,
        );
        let mut record = json!({"op":"record","penalties":[0,0,0],
            "row":{"kind":"play","declarer":1,"level":6,"suit":0,
                   "tricks":[0,0,0],"finish":"conceded","multiplier":1}});
        for (index, label) in ["Игра", "6 пики", "Пас", "Пас"].iter().enumerate() {
            t.send(
                json!({"op":"event","event":{"type":"bid","label":label,"seat":index%3}}),
                true,
            );
            t.historical_event("Игра", "9 пики", !correct && index == 3);
        }
        if correct {
            t.send(record.clone(), true);
            t.historical_event("Игра", "9 пики", true);
            record["op"] = json!("correct");
            record["index"] = json!(0);
        }
        t.replay();
        let before = t.load();
        let bids = if correct {
            &before["history"][0]["actions"]
        } else {
            &before["draft"]
        };
        assert_eq!(bids[0]["label"], "9 пики");
        assert_eq!(bids[1]["label"], "6 пики");
        for preview in [true, false] {
            record["preview"] = json!(preview);
            t.send(record.clone(), false);
            assert_eq!(t.load(), before);
            t.replay();
        }
    }
}

#[test]
fn old_blind_deal_preserves_its_choices_and_replay_digest() {
    let mut t = Table::new("old-ten", "sochi", false, false, true);
    t.historical_event(r#""revised_deal":true,"#, "", true);
    t.replay();
    let retry = json!({"op":"new","names":["A","B","C"],"dealer":2,
        "humans":1,"manual":false,"timed":false,"rules":{"profile":"sochi","blind":true},
        "game":"synthetic","rev":0,"token":"cmd-0-true"});
    let duplicate: Value =
        serde_json::from_str(&dispatch(t.dir.clone(), retry.to_string())).unwrap();
    assert_eq!(duplicate["state"], t.load());
    t.act("bid:31");
    for _ in 0..4 {
        t.send(json!({"op":"bot"}), true);
    }
    let old = t.act("to_misere");
    assert_eq!(old["game"]["contract"], "Мизер");
    t.replay();
}

#[test]
fn new_deals_in_legacy_tables_use_current_policy() {
    for op in ["next", "switch"] {
        let mut t = Table::new(&format!("upgrade-{op}"), "sochi", false, false, false);
        t.historical_event(r#""revised_deal":true,"#, "", true);
        t.concede();
        t.replay();
        let mut command = json!({"op":op,"revised_deal":false});
        if op == "switch" {
            command["rules"] = json!({"profile":"peter"});
        }
        t.send(command, true);
        let current: bool = t
            .db()
            .query_row(
                "SELECT json_extract(snapshot,'$.game.revised_deal') FROM games",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(current);
        t.replay();
    }
}

#[test]
fn blind_ten_cannot_turn_into_misere() {
    let mut t = Table::new("blind-ten", "sochi", false, false, true);
    t.act("bid:31");
    for _ in 0..4 {
        t.send(json!({"op":"bot"}), true);
    }
    let before = t.load();
    assert_eq!(before["game"]["phase"], "kitty");
    let options = before["game"]["actions"].as_array().unwrap();
    assert!(options.iter().all(|choice| choice["id"] != "to_misere"));
    t.send(json!({"op":"act","id":"to_misere"}), false);
    assert_eq!(t.load(), before);
    t.act("take");
    t.replay();
}

#[test]
fn nearby_close_replays_only_unanimous_completed_club_deals() {
    for profile in ["nk", "gdansk"] {
        let mut t = Table::new(&format!("club-{profile}"), profile, false, false, false);
        let agreement = json!({"deals":1, "seats":[0,1,2]});
        let close = json!({"op":"close","close_agreement":agreement});
        t.send(close.clone(), false);
        t.concede();
        let before = t.load();
        for bad in [
            json!({"deals":0,"seats":[0,1,2]}),
            json!({"deals":1,"seats":[0,1]}),
            json!({"deals":1,"seats":[0,1,1]}),
        ] {
            t.send(json!({"op":"close","close_agreement":bad}), false);
            assert_eq!(t.load(), before);
        }
        let after = t.send(close, true);
        assert_eq!(after["closed"], true);
        assert_eq!(after["close_agreement"], agreement);
        for field in ["ledger", "balances", "history", "dealer", "deal"] {
            assert_eq!(after[field], before[field]);
        }
        assert_eq!(t.load(), after);
        t.replay();
        let audit = |v: &Value| -> Value {
            serde_json::from_str(&dispatch(String::new(), v.to_string())).unwrap()
        };
        let mut check = json!({"op":"audit_table","closed":true,"game":null,
            "rules":after["rules"],"dealer":after["dealer"],"deal":after["deal"],
            "humans":3,"ledger":after["ledger"],"balances":after["balances"],
            "rounds":after["history"],"close_agreement":agreement,
            "checkpoint":{"dealer":2,"deals":0,"ledger":preferans_engine::score::Ledger::new(3)}});
        assert_eq!(audit(&check)["audited"], true, "{}", audit(&check));
        let mut chunk = check.clone();
        chunk["more"] = json!(true);
        chunk.as_object_mut().unwrap().remove("close_agreement");
        let checkpoint = audit(&chunk)["checkpoint"].clone();
        assert_eq!(checkpoint["deals"], 1);
        check["checkpoint"] = checkpoint;
        check["rounds"] = json!([]);
        assert_eq!(audit(&check)["audited"], true);
        for (key, bad) in [
            ("close_agreement", Value::Null),
            ("close_agreement", json!({"deals":1,"seats":[0,1,1]})),
            ("close_agreement", json!({"deals":2,"seats":[0,1,2]})),
            ("closed", json!(false)),
            ("game", json!({})),
            ("humans", json!(2)),
            ("deal", json!(3)),
            (
                "rules",
                json!(preferans_engine::model::Rules::preset("sochi")),
            ),
        ] {
            let mut corrupted = check.clone();
            corrupted[key] = bad;
            assert_eq!(audit(&corrupted)["ok"], false, "{key}");
        }
        check.as_object_mut().unwrap().remove("close_agreement");
        assert_eq!(audit(&check)["ok"], false);
    }
}

#[test]
fn held_bid_and_raise_replace_earlier_bids() {
    for (i, labels) in [
        ["6 пики", "7 БК", "Пас", "Здесь", "Пас"],
        ["Мизер", "9 пики", "Пас", "10 БК", "Пас"],
    ]
    .iter()
    .enumerate()
    {
        let mut t = Table::new(&format!("held-{i}"), "sochi", true, false, false);
        for (seat, label) in labels.iter().enumerate() {
            t.send(
                json!({"op":"event","event":{"type":"bid","label":label,"seat":seat%3}}),
                true,
            );
        }
        let before = t.load();
        t.send(
            json!({"op":"event","event":{"type":"bid","label":"Пас","seat":0}}),
            false,
        );
        let mut record = json!({"op":"record","penalties":[0,0,0],
            "row":{"kind":"play","level":7,"suit":3,"declarer":0,"whist":[1,2],
                   "tricks":[7,2,1],"finish":"played","multiplier":1}});
        t.send(record.clone(), false);
        assert_eq!(t.load(), before);
        record["row"]["level"] = json!(if i == 0 { 7 } else { 10 });
        record["row"]["suit"] = json!(4);
        t.send(record.clone(), true);
        record["op"] = json!("correct");
        record["index"] = json!(0);
        t.send(record, true);
        t.replay();
    }
}

#[test]
fn completed_bid_sets_the_minimum_contract() {
    for (i, label) in ["Мизер", "7", "6 БК", "6 червы"].iter().enumerate() {
        let mut t = Table::new(&format!("auction-{i}"), "sochi", true, false, false);
        for (seat, bid) in [*label, "Пас", "Пас"].iter().enumerate() {
            t.send(
                json!({"op":"event","event":{"type":"bid","label":bid,"seat":seat}}),
                true,
            );
        }
        let before = t.load();
        let mut record = json!({"op":"record","penalties":[0,0,0],
            "row":{"kind":"play","level":6,"suit":2,"declarer":0,"whist":[1,2],
                   "tricks":[6,2,2],"finish":"played","multiplier":1}});
        t.send(record.clone(), false);
        assert_eq!(t.load(), before);
        if i == 0 {
            record["row"] = json!({"kind":"misere","declarer":0,"tricks":[0,5,5],
                                "finish":"played","multiplier":1});
        } else {
            record["row"]["level"] = json!(7);
        }
        t.send(record, true);
        t.replay();
    }
}

fn run_solo(look: bool) -> usize {
    let mut t = Table::new(
        if look { "seen" } else { "blind" },
        "sochi",
        false,
        false,
        true,
    );
    if look {
        t.act("look");
    }
    t.act("bid:31");
    for _ in 0..4 {
        t.send(json!({"op":"bot"}), true);
    }
    let d = t.act("take");
    let hand = &d["game"]["hand"];
    let order = t.act(&format!("discard:{}:{}", hand[0], hand[1]));
    assert_eq!(order["game"]["phase"], "order");
    assert_eq!(order["game"]["hand"].as_array().unwrap().len(), 10);
    let whist = t.act("order:31");
    assert_eq!(whist["game"]["phase"], "whist");
    assert_eq!(whist["bot"], true);
    assert_eq!(whist["solo_hand"], t.load()["solo_hand"]);
    let n = whist["solo_hand"].as_array().unwrap().len();
    n
}

#[test]
fn own_blind_hand_remains_visible_after_order() {
    assert_eq!(run_solo(true), 10);
    assert_eq!(run_solo(false), 10);
}
