use preferans_engine::{api::dispatch, game::Game, model::PROFILES};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

struct Table(PathBuf);

impl Table {
    fn new(name: &str) -> Self {
        let dir = PathBuf::from("target").join(format!("clock-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn call(&self, mut cmd: Value, ok: bool) -> Value {
        cmd["game"] = json!("test");
        let r: Value =
            serde_json::from_str(&dispatch(self.0.to_str().unwrap().into(), cmd.to_string()))
                .unwrap();
        assert_eq!(r["ok"], ok, "{cmd} => {r}");
        r
    }

    fn ok(&self, cmd: Value) -> Value {
        self.call(cmd, true)
    }

    fn snapshot(&self) -> Value {
        let text: String = self
            .connection()
            .query_row("SELECT snapshot FROM games", [], |row| row.get(0))
            .unwrap();
        serde_json::from_str(&text).unwrap()
    }

    fn connection(&self) -> Connection {
        Connection::open(self.0.join("preferans.sqlite")).unwrap()
    }

    fn act(&self, rev: u32, id: &str, elapsed: u32) -> Value {
        self.ok(
            json!({"op":"act","token":format!("act-{rev}"),"rev":rev,"id":id,"elapsed_ms":elapsed}),
        )
    }
}

impl Drop for Table {
    fn drop(&mut self) {
        fs::remove_file(self.0.join("preferans.sqlite")).unwrap();
        fs::remove_dir(&self.0).unwrap();
    }
}

fn start(humans: usize) -> Value {
    json!({"op":"new","token":"create","rev":0,"names":["A","B","C"],"humans":humans,"manual":false,
           "dealer":2,"rules":{"profile":"sochi"},"timed":true})
}

fn take_kitty(t: &Table, bid: &str) -> Value {
    t.ok(start(3));
    t.act(1, bid, 0);
    t.act(2, "pass", 0);
    t.act(3, "pass", 0);
    let response = t.act(4, "take", 0);
    assert_eq!(response["state"]["game"]["phase"], "discard");
    response
}

#[test]
fn discard_pair_is_one_private_decision_across_reload_and_replay() {
    let t = Table::new("discard-pair");
    let turn = take_kitty(&t, "bid:0");
    let game = &turn["state"]["game"];
    let hand = game["hand"].as_array().unwrap();
    assert_eq!(hand.len(), 12);
    let actions = game["actions"].as_array().unwrap();
    assert_eq!(actions.len(), 12);
    for (action, card) in actions.iter().zip(hand) {
        assert_eq!(action["id"], format!("card:{card}"));
    }
    let (a, b) = (&hand[11], &hand[0]);
    let foreign = (0..32).find(|c| !hand.contains(&json!(c))).unwrap();
    let other = t.ok(json!({"op":"table","seat":1}));
    t.ok(json!({"op":"clock_save","rev":5,"token":"save","elapsed_ms":25000}));
    let before = t.snapshot();
    let cmd = json!({"op":"act","rev":6,"token":"pair","elapsed_ms":27000,
        "id":format!("discard:{a}:{b}")});
    for id in [
        format!("discard:{a}:{a}"),
        format!("discard:{a}:{foreign}"),
        format!("discard:{foreign}:{b}"),
        format!("discard:{a}:32"),
        format!("discard:{a}:0{b}"),
        format!("discard:+{a}:{b}"),
        format!("discard:{a}:{b}:0"),
        format!("discard:{a}"),
    ] {
        let mut bad = cmd.clone();
        bad["id"] = json!(id);
        t.call(bad, false);
        assert_eq!(t.snapshot(), before);
    }
    for (key, value) in [
        ("rev", json!(5)),
        ("token", json!("save")),
        ("elapsed_ms", json!(24000)),
    ] {
        let mut bad = cmd.clone();
        bad[key] = value;
        t.call(bad, false);
        assert_eq!(t.snapshot(), before);
    }
    let accepted = t.ok(cmd.clone());
    assert_eq!(accepted["rev"], 7);
    let state = &accepted["state"];
    assert_eq!(state["reserves"], json!([293000, 300000, 300000]));
    assert_eq!(state["elapsed_ms"], 0);
    assert_eq!(state["game"]["phase"], "order");
    assert_eq!(state["game"]["hand"], json!(&hand[1..11]));
    assert_eq!(state["game"]["bids"], game["bids"]);
    assert_eq!(t.snapshot()["game"]["discard"], json!([a, b]));
    let private = t.ok(json!({"op":"table","seat":1}));
    let viewer = &private["state"]["game"];
    assert_eq!(viewer["hand"], other["state"]["game"]["hand"]);
    assert_eq!(viewer["actions"], json!([]));
    assert_eq!(viewer["bids"], game["bids"]);
    assert!(viewer.get("discard").is_none());
    assert_eq!(t.ok(cmd.clone())["rev"], 7);
    let mut wrong_phase = cmd;
    wrong_phase["id"] = json!(format!("discard:{}:{}", hand[1], hand[2]));
    wrong_phase["rev"] = json!(7);
    t.call(wrong_phase.clone(), false);
    wrong_phase["token"] = json!("wrong-phase");
    t.call(wrong_phase, false);
    assert_eq!(&t.ok(json!({"op":"load"}))["state"], state);
    assert_eq!(t.ok(json!({"op":"replay"}))["verified"], 7);
}

#[test]
fn expired_pair_uses_one_bot_card_and_recovers_the_legacy_remainder() {
    let t = Table::new("discard-expired");
    let turn = take_kitty(&t, "bid:15");
    let hand = &turn["state"]["game"]["hand"];
    let mut game: Game = serde_json::from_value(t.snapshot()["game"].take()).unwrap();
    game.act(&game.bot_action()).unwrap();
    let late = t.act(5, &format!("discard:{}:{}", hand[0], hand[1]), 320000);
    assert_eq!(late["state"]["reserves"][0], 0);
    let loaded = t.ok(json!({"op":"load"}));
    assert_eq!(loaded["state"]["game"], game.view());
    let remaining = loaded["state"]["game"]["hand"].as_array().unwrap();
    assert_eq!(remaining.len(), 11);
    let pair = format!("discard:{}:{}", remaining[0], remaining[1]);
    t.call(
        json!({"op":"act","id":pair,"token":"extra","rev":6,"elapsed_ms":0}),
        false,
    );
    assert_eq!(t.ok(json!({"op":"load"}))["state"], loaded["state"]);
    let finished = t.act(6, &format!("card:{}", remaining[0]), 0);
    assert_eq!(finished["state"]["game"]["phase"], "play");
    assert_eq!(t.ok(json!({"op":"replay"}))["verified"], 7);
}

#[test]
fn legacy_commands_have_no_clock_and_manual_mode_cannot_enable_one() {
    let t = Table::new("legacy");
    let mut cmd = start(3);
    cmd["manual"] = json!(true);
    t.call(cmd.clone(), false);
    cmd["manual"] = json!(false);
    for bad in [json!(null), json!("true"), json!(1)] {
        cmd["timed"] = bad;
        t.call(cmd.clone(), false);
    }
    cmd.as_object_mut().unwrap().remove("timed");
    let legacy = t.ok(cmd);
    for name in ["reserves", "elapsed_ms"] {
        assert!(legacy["state"].get(name).is_none());
    }
    assert!(t.snapshot().get("clock").is_none());
    for op in ["timeout", "clock_save"] {
        t.call(
            json!({"op":op,"token":"no","rev":1,"elapsed_ms":320000}),
            false,
        );
    }
    t.ok(json!({"op":"act","rev":1,"token":"pass","id":"pass"}));
    assert_eq!(t.ok(json!({"op":"replay"}))["verified"], 2);
}

#[test]
fn saved_time_is_monotone_and_charged_once_after_reload() {
    let t = Table::new("pause");
    let first = t.ok(start(3));
    assert_eq!(first["state"]["reserves"], json!([300000, 300000, 300000]));
    assert_eq!(first["state"]["elapsed_ms"], 0);
    t.call(
        json!({"op":"act","rev":1,"token":"missing","id":"pass"}),
        false,
    );
    for bad in [
        json!(-1),
        json!(320001),
        json!(0.1),
        json!("1000"),
        Value::Null,
    ] {
        t.call(
            json!({"op":"act","rev":1,"token":"bad","id":"pass","elapsed_ms":bad}),
            false,
        );
    }
    let save = json!({"op":"clock_save","rev":1,"token":"save","elapsed_ms":26000});
    let paused = t.ok(save.clone());
    assert_eq!(t.ok(save)["rev"], 2);
    assert_eq!(paused["state"]["elapsed_ms"], 26000);
    assert_eq!(paused["state"]["reserves"], first["state"]["reserves"]);
    assert_eq!(paused["state"]["game"], first["state"]["game"]);
    let other = t.ok(json!({"op":"table","seat":1}));
    assert_eq!(other["state"]["elapsed_ms"], 26000);
    assert_eq!(other["state"]["reserves"], first["state"]["reserves"]);
    for invalid in [
        json!({"op":"clock_save","rev":1,"token":"old","elapsed_ms":27000}),
        json!({"op":"clock_save","rev":2,"token":"equal","elapsed_ms":26000}),
        json!({"op":"clock_save","rev":2,"token":"back","elapsed_ms":25999}),
        json!({"op":"clock_save","rev":2,"token":"late","elapsed_ms":320000}),
        json!({"op":"act","rev":2,"token":"back","id":"pass","elapsed_ms":25999}),
        json!({"op":"act","rev":2,"token":"bad","id":"invalid","elapsed_ms":30000}),
        json!({"op":"timeout","rev":2,"token":"early","elapsed_ms":319999}),
        json!({"op":"timeout","rev":2,"token":"missing"}),
    ] {
        t.call(invalid, false);
    }
    assert_eq!(t.ok(json!({"op":"load"}))["state"], paused["state"]);
    let turn = t.act(2, "pass", 27000);
    assert_eq!(turn["state"]["elapsed_ms"], 0);
    assert_eq!(turn["state"]["reserves"], json!([293000, 300000, 300000]));
    assert_eq!(
        t.act(3, "pass", 20000)["state"]["reserves"],
        turn["state"]["reserves"]
    );
    assert_eq!(t.ok(json!({"op":"replay"}))["verified"], 4);
    t.connection()
        .execute(
            "UPDATE events SET command=json_set(command,'$.elapsed_ms',19000) WHERE rev=3",
            [],
        )
        .unwrap();
    let failed = t.call(json!({"op":"replay"}), false);
    assert!(failed["error"].as_str().unwrap().contains("шаге 3"));
}

#[test]
fn timed_out_input_is_one_bot_choice_even_with_zero_reserve() {
    let t = Table::new("expired");
    let mut cmd = start(3);
    cmd["rules"]["blind"] = json!(true);
    let first = t.ok(cmd);
    let mut game: Game = serde_json::from_value(t.snapshot()["game"].take()).unwrap();
    assert_eq!(game.bot_action(), "look");
    game.act("look").unwrap();
    let expired = t.act(1, "pass", 320000);
    assert_eq!(expired["state"]["reserves"], json!([0, 300000, 300000]));
    assert_eq!(expired["state"]["elapsed_ms"], 0);
    assert_eq!(expired["state"]["game"], game.view());
    assert_eq!(expired["state"]["ledger"], first["state"]["ledger"]);
    assert_eq!(expired["state"]["closed"], false);
    t.call(
        json!({"op":"timeout","rev":2,"token":"early","elapsed_ms":19999}),
        false,
    );
    let timeout = json!({"op":"timeout","rev":2,"token":"out","elapsed_ms":20000});
    game.act(&game.bot_action()).unwrap();
    let auto = t.ok(timeout.clone());
    assert_eq!(auto["state"]["game"], game.view());
    assert_eq!(auto["state"]["reserves"], expired["state"]["reserves"]);
    assert_eq!(t.ok(timeout)["rev"], 3);
    t.call(
        json!({"op":"act","rev":2,"token":"old","id":"pass","elapsed_ms":20000}),
        false,
    );
    assert_eq!(t.ok(json!({"op":"replay"}))["verified"], 3);
}

#[test]
fn each_decision_gets_grace_and_only_the_unspent_reserve() {
    let t = Table::new("reserve");
    let mut cmd = start(1);
    cmd["rules"]["blind"] = json!(true);
    t.ok(cmd);
    let revealed = t.act(1, "look", 310000);
    assert_eq!(revealed["state"]["reserves"], json!([10000]));
    assert_eq!(revealed["state"]["game"]["actor"], 0);
    t.ok(json!({"op":"clock_save","rev":2,"token":"save","elapsed_ms":29999}));
    t.call(
        json!({"op":"timeout","rev":3,"token":"early","elapsed_ms":29999}),
        false,
    );
    let expired = t.ok(json!({"op":"timeout","rev":3,"token":"expired","elapsed_ms":30000}));
    assert_eq!(expired["state"]["elapsed_ms"], 0);
    assert_eq!(expired["state"]["reserves"], json!([0]));
    assert_eq!(expired["state"]["bot"], true);
    assert_eq!(t.ok(json!({"op":"replay"}))["verified"], 4);
}

#[test]
fn no_bot_charges_and_timers_work_with_each_profile() {
    for profile in PROFILES {
        let t = Table::new(profile);
        let mut cmd = start(1);
        cmd["rules"]["profile"] = json!(profile);
        let first = t.ok(cmd);
        assert_eq!(first["state"]["reserves"], json!([300000]));
        let after = t.act(1, "pass", 20001);
        assert_eq!(after["state"]["reserves"], json!([299999]));
        assert_eq!(after["state"]["bot"], true);
        for op in ["timeout", "act", "clock_save"] {
            t.call(
                json!({"op":op,"rev":2,"token":"bad","elapsed_ms":30000,"id":"pass"}),
                false,
            );
        }
        let bot = t.ok(json!({"op":"bot","rev":2,"token":"bot"}));
        assert_eq!(bot["state"]["reserves"], after["state"]["reserves"]);
        assert_eq!(t.ok(json!({"op":"replay"}))["verified"], 3);
    }
}

#[test]
fn peek_is_atomic_across_reload_duplicate_token_and_replay() {
    let t = Table::new("peek");
    let mut cmd = start(1);
    cmd["allow_peek"] = json!(true);
    let mut current = t.ok(cmd);
    t.call(json!({"op":"table","seat":0}), false);
    t.call(
        json!({"op":"peek_start","rev":1,"token":"auction","target":1,"elapsed_ms":500}),
        false,
    );
    for _ in 0..50 {
        let rev = current["rev"].as_u64().unwrap() as u32;
        let s = &current["state"];
        if let Some(target) = s["peek"]["targets"].get(0) {
            let cmd = json!({"op":"peek_start","token":"watch","rev":rev,"target":target,"elapsed_ms":27001});
            t.call(
                json!({"op":"peek","token":"old","rev":rev,"target":target,"elapsed_ms":27001}),
                false,
            );
            let result = t.ok(cmd.clone());
            assert_eq!(result["state"]["peek"]["pending"], true);
            assert_eq!(result["rev"], rev + 1);
            assert_eq!(result["state"]["elapsed_ms"], 27001);
            assert_eq!(result["state"]["game"], s["game"]);
            assert_eq!(result["state"]["balances"], s["balances"]);
            assert_eq!(t.ok(cmd)["state"], result["state"]);
            t.call(
                json!({"op":"peek_start","token":"again","rev":rev+1,"target":target,"elapsed_ms":27002}),
                false,
            );
            t.call(
                json!({"op":"peek_start","token":"stale","rev":rev,"target":target,"elapsed_ms":27002}),
                false,
            );
            assert_eq!(t.ok(json!({"op":"load"}))["state"], result["state"]);
            assert_eq!(t.ok(json!({"op":"replay"}))["verified"], rev + 1);
            let id = s["game"]["actions"][0]["id"].as_str().unwrap();
            let finish = json!({"op":"peek_finish","rev":rev+1,"token":"finish","held_ms":0,"revealed":false,"elapsed_ms":27002});
            let closed = t.ok(finish.clone());
            assert_eq!(closed["state"]["peek"], json!({"used":true}));
            assert_eq!(t.ok(finish)["state"], closed["state"]);
            assert_eq!(t.ok(json!({"op":"replay"}))["verified"], rev + 2);
            let played = t.act(rev + 2, id, 28000);
            assert_eq!(played["state"]["reserves"], json!([292000]));
            assert_eq!(t.ok(json!({"op":"replay"}))["verified"], rev + 3);
            return;
        }
        if s["bot"] == true {
            current = t.ok(json!({"op":"bot","token":format!("b{rev}"),"rev":rev}));
        } else if s["game"].is_null() {
            current = t.ok(json!({"op":"next","token":format!("n{rev}"),"rev":rev}));
        } else {
            let actions = s["game"]["actions"].as_array().unwrap();
            let id = ["whist", "closed", "pass"]
                .into_iter()
                .find(|id| actions.iter().any(|a| a["id"] == *id))
                .unwrap_or_else(|| actions[0]["id"].as_str().unwrap());
            current = t.act(rev, id, 0);
        }
    }
    panic!("No eligible decision reached");
}

#[test]
fn dummy_hand_time_belongs_to_its_controller() {
    let t = Table::new("dummy");
    let mut cmd = start(2);
    cmd["names"] = json!(["A", "B"]);
    cmd["dealer"] = json!(1);
    let mut r = t.ok(cmd);
    for (i, id) in ["bid:1", "pass", "take", "", "", "order:1", "whist"]
        .iter()
        .enumerate()
    {
        let choice = if id.is_empty() {
            r["state"]["game"]["actions"][0]["id"].as_str().unwrap()
        } else {
            id
        };
        r = t.act(i as u32 + 1, choice, 0);
    }
    let game = &r["state"]["game"];
    assert_eq!(game["actor"], 1);
    assert_eq!(game["playing"], 2);
    let played = t.act(8, game["actions"][0]["id"].as_str().unwrap(), 20123);
    assert_eq!(played["state"]["reserves"], json!([300000, 299877]));
    assert_eq!(t.ok(json!({"op":"replay"}))["verified"], 9);
}
