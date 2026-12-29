use preferans_engine::api::dispatch;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::path::PathBuf;

struct TestDb(PathBuf);
impl TestDb {
    fn new(case: &str) -> Self {
        let path = PathBuf::from("target").join(format!("try-again-{case}-{}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn request(&self, v: Value, ok: bool) -> Value {
        let r: Value =
            serde_json::from_str(&dispatch(self.0.to_str().unwrap().into(), v.to_string()))
                .unwrap();
        assert_eq!(r["ok"], ok, "{v} -> {r}");
        r
    }
    fn stored(&self) -> (String, i64, i64) {
        let conn = Connection::open(self.0.join("preferans.sqlite")).unwrap();
        conn.query_row(
            "SELECT snapshot,rev,(SELECT count(*) FROM events) FROM games WHERE id='solo'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
    }
}
impl Drop for TestDb {
    fn drop(&mut self) {
        std::fs::remove_file(self.0.join("preferans.sqlite")).unwrap();
        std::fs::remove_dir(&self.0).unwrap();
    }
}
fn new_game() -> Value {
    json!({"op":"new","token":"setup","game":"solo","owner":"main","names":["A","B","C"],"rev":0,"dealer":2,"manual":false,"humans":1,"ai_v1":[2,3],"timed":true,"rules":{"profile":"sochi","target":100}})
}

#[test]
fn rejects_stale_steps_and_preserves_every_original_event() {
    check_journal(false);
    check_journal(true);
}

fn check_journal(paired: bool) {
    let db = TestDb::new(if paired { "pair" } else { "deal" });
    let mut turn = db.request(new_game(), true);
    let mut actions = vec![];
    let mut positions = vec![];
    for i in 0..110 {
        let s = &turn["state"];
        if s["game"].is_null() {
            break;
        }
        let mut cmd =
            json!({"op":"bot","game":"solo","token":format!("step{i}"),"rev":turn["rev"]});
        if s["bot"] == false {
            let id = if i == 0 {
                json!("bid:31")
            } else if paired && s["game"]["phase"] == "discard" {
                let hand = &s["game"]["hand"];
                json!(format!("discard:{}:{}", hand[0], hand[1]))
            } else {
                s["game"]["actions"][0]["id"].clone()
            };
            cmd["op"] = json!("act");
            cmd["id"] = id.clone();
            cmd["elapsed_ms"] = json!(21000);
            if s["game"]["phase"] == "play" && s["game"]["hand"].as_array().unwrap().len() == 1 {
                // A manual tap arrives exactly at the expiry boundary. Rust takes over.
                cmd["id"] = json!("late-tap");
                cmd["elapsed_ms"] = json!(20000 + s["reserves"][0].as_u64().unwrap());
            }
            actions.push(id);
            positions.push(s["game"].clone());
        }
        turn = db.request(cmd, true);
    }
    assert!(turn["state"]["game"].is_null());
    let original = db.stored();
    let rev = &turn["rev"].clone();
    let mut cmd = json!({"op":"study","game":"solo","branch":"lesson","rev":rev});
    let study = db.request(cmd.clone(), true);
    assert_eq!(study["points"].as_array().unwrap().len(), actions.len());
    assert_eq!(study["points"][0]["auto"], false);
    assert_eq!(study["points"][actions.len() - 1]["auto"], true);
    let discard = positions
        .iter()
        .position(|g| g["phase"] == "discard")
        .unwrap();
    let count = positions.iter().filter(|g| g["phase"] == "discard").count();
    assert_eq!(count, if paired { 1 } else { 2 });
    if paired {
        let label = study["points"][discard]["label"].as_str().unwrap();
        let choices = &positions[discard]["actions"];
        for i in 0..2 {
            assert!(label.contains(choices[i]["label"].as_str().unwrap()));
        }
    }
    assert!(positions.iter().any(|g| g["phase"] == "play"));
    cmd["op"] = json!("practice");
    cmd["from"] = json!(-1);
    cmd["step"] = json!(0);
    let mut lesson = db.request(cmd.clone(), true);
    db.request(cmd.clone(), false);
    cmd.as_object_mut().unwrap().remove("from");
    for (id, pos) in actions.iter().zip(&positions) {
        assert_eq!(&lesson["state"]["game"], pos);
        assert!(lesson["state"]["reserves"].is_null());
        cmd["step"] = lesson["rev"].clone();
        cmd["id"] = json!("invalid");
        db.request(cmd.clone(), false);
        cmd["id"] = id.clone();
        lesson = db.request(cmd.clone(), true);
    }
    assert_eq!(lesson["result"], study["original"]);
    assert!(lesson["difference"].is_null());
    assert_eq!(lesson["saved"], 0);
    // A single pair can replay either journal, in either selection order.
    cmd["step"] = lesson["rev"].clone();
    cmd["from"] = json!(discard);
    lesson = db.request(cmd.clone(), true);
    cmd.as_object_mut().unwrap().remove("from");
    let hand = &positions[discard]["hand"];
    cmd["step"] = lesson["rev"].clone();
    cmd["id"] = json!(format!("discard:{}:{}", hand[0], hand[0]));
    db.request(cmd.clone(), false);
    cmd["id"] = json!(format!("discard:{}:{}", hand[1], hand[0]));
    lesson = db.request(cmd.clone(), true);
    assert_eq!(lesson["state"]["game"], positions[discard + count]);
    assert!(lesson["difference"].is_null());
    cmd["step"] = lesson["rev"].clone();
    cmd["id"] = actions[discard + count].clone();
    lesson = db.request(cmd.clone(), true);
    assert!(lesson["difference"].is_null());
    if paired {
        cmd["step"] = lesson["rev"].clone();
        cmd["from"] = json!(discard);
        lesson = db.request(cmd.clone(), true);
        cmd.as_object_mut().unwrap().remove("from");
        for i in [1, 0] {
            cmd["step"] = lesson["rev"].clone();
            cmd["id"] = json!(format!("card:{}", hand[i]));
            lesson = db.request(cmd.clone(), true);
            assert!(lesson["difference"].is_null());
        }
        assert_eq!(lesson["state"]["game"], positions[discard + count]);
        cmd["step"] = lesson["rev"].clone();
        cmd["id"] = actions[discard + count].clone();
        lesson = db.request(cmd.clone(), true);
        assert!(lesson["difference"].is_null());
    }
    for phase in ["play", "discard"] {
        let i = positions.iter().position(|g| g["phase"] == phase).unwrap();
        cmd["step"] = lesson["rev"].clone();
        cmd["from"] = json!(i);
        lesson = db.request(cmd.clone(), true);
        assert_eq!(lesson["state"]["game"], positions[i]);
    }
    cmd.as_object_mut().unwrap().remove("from");
    cmd["step"] = lesson["rev"].clone();
    cmd["id"] = if paired {
        json!(format!("discard:{}:{}", hand[0], hand[2]))
    } else {
        lesson["state"]["game"]["actions"][1]["id"].clone()
    };
    let changed = db.request(cmd.clone(), true);
    assert_eq!(changed["difference"]["stage"], "Снос");
    assert_ne!(
        changed["difference"]["before"],
        changed["difference"]["after"]
    );
    assert_eq!(db.stored(), original);
    assert_eq!(
        db.request(json!({"op":"statistics","owner":"main"}), true)["rows"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    cmd["step"] = changed["rev"].clone();
    cmd["from"] = json!(-1);
    let mut close = cmd.clone();
    close["op"] = json!("practice_end");
    db.request(close, true);
    db.request(cmd.clone(), false);
    // The animation payload is deliberately transient (Session.final_trick).
    turn["state"].as_object_mut().unwrap().remove("final_trick");
    assert_eq!(
        db.request(json!({"op":"load","game":"solo"}), true)["state"],
        turn["state"]
    );
    assert_eq!(
        db.request(json!({"op":"replay","game":"solo"}), true)["verified"],
        *rev
    );
    assert_eq!(db.stored(), original);
    cmd["op"] = json!("study");
    let conn = Connection::open(db.0.join("preferans.sqlite")).unwrap();
    let last_event: String = conn
        .query_row(
            "SELECT digest FROM events WHERE game='solo' AND rev=1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        conn.execute(
            "UPDATE events SET digest='damaged' WHERE game='solo' AND rev=1",
            []
        )
        .unwrap(),
        1
    );
    db.request(cmd.clone(), false);
    assert_eq!(
        conn.execute(
            "UPDATE events SET digest=?1 WHERE game='solo' AND rev=1",
            [last_event]
        )
        .unwrap(),
        1
    );
    drop(conn);
    db.request(cmd.clone(), true);
    db.request(
        json!({"op":"next","game":"solo","rev":rev,"token":"next"}),
        true,
    );
    cmd["op"] = json!("practice");
    cmd["step"] = json!(0);
    db.request(cmd, false);
}

#[test]
fn rejects_wrong_levels_foreign_scores_and_multiplayer_study() {
    let db = TestDb::new("players");
    for levels in [json!([1]), json!([0, 4]), json!([1, 1, 1]), json!(null)] {
        let mut v = new_game();
        v["ai_v1"] = levels;
        db.request(v, false);
    }
    let mut v = new_game();
    v["humans"] = json!(3);
    v.as_object_mut().unwrap().remove("ai_v1");
    db.request(v, true);
    db.request(
        json!({"op":"study","game":"solo","rev":1,"branch":"unsafe"}),
        false,
    );
    db.request(
        json!({"op":"players","players":{"selected":"other","items":{"main":{"name":"A"}}}}),
        false,
    );
    let mut players = json!({"selected":"other","items":{"main":{"name":"A"},"other":{"name":"B","solved":["pass"]}}});
    db.request(json!({"op":"players","players":players}), true);
    let same = db.request(json!({"op":"catalog"}), true);
    assert_eq!(same["players"], players);
    assert_eq!(same["games"], json!([]));
    assert_eq!(
        db.request(json!({"op":"statistics","owner":"other"}), true)["rows"],
        json!([])
    );
    players["selected"] = json!("main");
    db.request(json!({"op":"players","players":players}), true);
    assert_eq!(
        db.request(json!({"op":"catalog"}), true)["games"][0]["id"],
        "solo"
    );
}

#[path = "../src/practice_gap.rs"]
mod practice_gap;
#[test]
fn covers_contract_shortfall_for_every_legal_count() {
    for target in 6u32..=10 {
        for before in 0..=10 {
            for after in 0..=10 {
                let expected =
                    target.saturating_sub(before) as i32 - target.saturating_sub(after) as i32;
                assert_eq!(
                    practice_gap::saved_shortfall(target as i32, before as i32, after as i32),
                    expected
                );
            }
        }
    }
}
