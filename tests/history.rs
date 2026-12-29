use preferans_engine::api::dispatch;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Self {
        let dir = PathBuf::from("target").join(format!("history-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn connection(&self) -> Connection {
        Connection::open(self.0.join("preferans.sqlite")).unwrap()
    }

    fn call(&self, command: Value, expected: bool) -> Value {
        let response = dispatch(self.0.to_str().unwrap().into(), command.to_string());
        let result: Value = serde_json::from_str(&response).unwrap();
        assert_eq!(result["ok"], expected, "{command} => {result}");
        result
    }

    fn create(&self, game: &str, manual: bool, humans: usize) -> Value {
        self.call(
            json!({"op":"new","game":game,"rev":0,"token":"start",
            "names":["A","B","C"],"manual":manual,"humans":humans,"dealer":2,
            "rules":{"profile":"sochi","target":100}}),
            true,
        )
    }

    fn counts(&self, id: &str) -> (i64, i64, i64) {
        self.connection()
            .query_row(
                "SELECT (SELECT count(*) FROM games WHERE id=?1),
                    (SELECT count(*) FROM events WHERE game=?1),
                    (SELECT count(*) FROM traces WHERE game=?1)",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_file(self.0.join("preferans.sqlite")).unwrap();
        fs::remove_dir(&self.0).unwrap();
    }
}

#[test]
fn clear_checks_every_revision_and_rolls_back_the_whole_selection() {
    let db = Fixture::new("clear");
    let clear_request = || {
        let catalog = db.call(json!({"op":"catalog"}), true);
        assert!(catalog["closed_digest"]
            .as_str()
            .is_some_and(|s| !s.is_empty()));
        json!({"op":"clear_history","confirmed":true,"closed_digest":catalog["closed_digest"]})
    };
    db.call(clear_request(), false);
    for game in ["first", "second"] {
        let stale = clear_request();
        db.create(game, true, 3);
        db.call(
            json!({"op":"close","game":game,"token":"finish","rev":1}),
            true,
        );
        db.call(stale, false);
    }
    let clear = clear_request();
    db.create("open", false, 1);
    assert_eq!(clear, clear_request());
    for invalid in [
        json!({"op":"clear_history","closed_digest":clear["closed_digest"]}),
        json!({"op":"clear_history","confirmed":true}),
        json!({"op":"clear_history","confirmed":true,"closed_digest":""}),
        json!({"op":"clear_history","confirmed":true,"closed_digest":clear["closed_digest"],"preview":true}),
    ] {
        db.call(invalid, false);
        assert_eq!(db.counts("first"), (1, 2, 2));
    }
    let conn = db.connection();
    conn.execute("UPDATE games SET updated=0 WHERE id='second'", [])
        .unwrap();
    assert_eq!(clear_request(), clear);
    conn.execute("UPDATE games SET rev=3 WHERE id='second'", [])
        .unwrap();
    db.call(clear.clone(), false);
    assert_ne!(clear_request(), clear);
    conn.execute("UPDATE games SET rev=2 WHERE id='second'", [])
        .unwrap();
    conn.execute_batch(
        "CREATE TRIGGER interrupt BEFORE DELETE ON games WHEN OLD.id='second'
                         BEGIN SELECT RAISE(ABORT,'test fault'); END;",
    )
    .unwrap();
    db.call(clear.clone(), false);
    assert_eq!(db.counts("first"), (1, 2, 2));
    assert_eq!(db.counts("second"), (1, 2, 2));
    conn.execute_batch("DROP TRIGGER interrupt").unwrap();
    assert_eq!(db.call(clear, true)["removed"], 2);
    assert_eq!(db.counts("first"), (0, 0, 0));
    assert_eq!(db.counts("second"), (0, 0, 0));
    assert_eq!(db.counts("open"), (1, 1, 1));
}

#[test]
fn surrender_before_scoring_can_only_be_deleted_with_verified_history() {
    let db = Fixture::new("first-deal");
    db.create("solo", false, 1);
    let end = db.call(
        json!({"op":"surrender","game":"solo","rev":1,"token":"end"}),
        true,
    );
    assert_eq!(end["state"]["history"], json!([]));
    assert_eq!(end["state"]["total"], json!([0, 0, 0]));
    assert_eq!(
        db.call(json!({"op":"replay","game":"solo"}), true)["verified"],
        2
    );
    db.call(
        json!({"op":"cancel","game":"solo","rev":2,"confirmed":true}),
        false,
    );
    let catalog = db.call(json!({"op":"catalog"}), true);
    let clear =
        json!({"op":"clear_history","confirmed":true,"closed_digest":catalog["closed_digest"]});
    let conn = db.connection();
    let before = db.counts("solo");
    conn.execute("UPDATE games SET checksum='damaged'", [])
        .unwrap();
    db.call(clear.clone(), false);
    assert_eq!(db.counts("solo"), before);
    conn.execute(
        "UPDATE games SET checksum=(SELECT digest FROM events WHERE rev=2)",
        [],
    )
    .unwrap();
    assert_eq!(db.call(clear, true)["removed"], 1);
    assert_eq!(db.counts("solo"), (0, 0, 0));
}

#[test]
fn cancel_requires_confirmation_and_an_open_current_game() {
    let db = Fixture::new("cancel");
    db.create("open", false, 1);
    let other = db.create("other", true, 3);
    db.create("closed", true, 3);
    db.call(
        json!({"op":"close","game":"closed","token":"finish","rev":1}),
        true,
    );
    for rejected in [
        json!({"op":"cancel","game":"closed","rev":2,"confirmed":true}),
        json!({"op":"cancel","game":"open","rev":1}),
        json!({"op":"cancel","game":"open","rev":1,"confirmed":"true"}),
        json!({"op":"cancel","game":"open","rev":0,"confirmed":true}),
        json!({"op":"cancel","game":"open","rev":1,"confirmed":true,"preview":true}),
    ] {
        db.call(rejected, false);
    }
    let cancel = json!({"op":"cancel","game":"open","rev":1,"confirmed":true});
    assert_eq!(db.call(cancel, true)["removed"], 1);
    assert_eq!(
        db.call(json!({"op":"load","game":"other"}), true)["state"],
        other["state"]
    );
    assert_eq!(db.counts("open"), (0, 0, 0));
    db.call(json!({"op":"load","game":"open"}), false);
    assert_eq!(db.counts("open"), (0, 0, 0));
    assert_eq!(
        db.call(json!({"op":"replay","game":"closed"}), true)["verified"],
        2
    );
}

#[test]
fn only_solo_can_surrender_and_legacy_snapshots_still_replay() {
    let db = Fixture::new("eligibility");
    for (game, manual, humans) in [("paper", true, 3), ("table", false, 3), ("mixed", false, 2)] {
        let created = db.create(game, manual, humans);
        assert_eq!(created["state"]["can_surrender"], false);
        assert_eq!(created["state"]["surrendered"], false);
        db.call(
            json!({"game":game,"op":"surrender","rev":1,"token":"end"}),
            false,
        );
        let snapshot: String = db
            .connection()
            .query_row("SELECT snapshot FROM games WHERE id=?1", [game], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(!snapshot.contains("\"surrendered\""));
        assert_eq!(
            db.call(json!({"op":"replay","game":game}), true)["verified"],
            1
        );
    }
    let catalog = db.call(json!({"op":"catalog"}), true);
    assert!(catalog["games"]
        .as_array()
        .unwrap()
        .iter()
        .all(|g| g["surrendered"] == false));
}

#[test]
fn surrender_keeps_finished_scores_and_is_terminal_and_replayable() {
    let db = Fixture::new("solo");
    let mut current = db.create("solo", false, 1);
    assert_eq!(current["state"]["can_surrender"], true);
    for step in 0..100 {
        let state = &current["state"];
        if state["game"].is_null() {
            break;
        }
        let op = if state["bot"] == true { "bot" } else { "act" };
        let action = if step == 0 {
            json!("bid:31")
        } else {
            state["game"]["actions"][0]["id"].clone()
        };
        current = db.call(
            json!({"game":"solo","op":op,"id":action,"rev":current["rev"],
                                "token":format!("step-{step}")}),
            true,
        );
    }
    assert_eq!(current["state"]["history"].as_array().unwrap().len(), 1);
    assert_ne!(current["state"]["total"], json!([0, 0, 0]));
    let next = db.call(
        json!({"game":"solo","op":"next","rev":current["rev"],"token":"next"}),
        true,
    );
    assert!(next["state"]["game"].is_object());
    db.call(
        json!({"game":"solo","op":"surrender","rev":current["rev"],"token":"old"}),
        false,
    );
    let end = json!({"game":"solo","op":"surrender","rev":next["rev"],"token":"end"});
    let saved = db.call(end.clone(), true);
    let state = &saved["state"];
    assert_eq!(state["surrendered"], true);
    assert_eq!(state["closed"], true);
    assert_eq!(state["can_surrender"], false);
    assert_eq!(state["bot"], false);
    assert!(state["game"].is_null());
    for field in [
        "ledger", "history", "segments", "balances", "total", "deal", "dealer",
    ] {
        assert_eq!(state[field], current["state"][field], "{field}");
    }
    assert_eq!(db.call(end, true)["rev"], saved["rev"]);
    for op in ["next", "bot", "act", "surrender", "switch"] {
        db.call(
            json!({"game":"solo","op":op,"rev":saved["rev"],"token":format!("again-{op}"),
                      "rules":{"profile":"peter"}}),
            false,
        );
    }
    assert_eq!(
        db.call(json!({"game":"solo","op":"load"}), true)["state"],
        *state
    );
    assert_eq!(
        db.call(json!({"game":"solo","op":"replay"}), true)["verified"],
        saved["rev"]
    );
    let catalog = db.call(json!({"op":"catalog"}), true);
    assert_eq!(catalog["games"][0]["surrendered"], true);
    assert_eq!(catalog["games"][0]["closed"], true);
}

#[test]
fn hussar_without_dummy_replays_digital_and_manual_tables() {
    let db = Fixture::new("duo");
    let new = |name: &str, manual: bool| json!({"op":"new","game":name,"token":"start","rev":0,
        "names":["A","B"],"humans":2,"manual":manual,"dealer":1,
        "rules":{"profile":"sochi","no_dummy":true}});
    let mut invalid = new("bad", true);
    invalid["names"] = json!(["A", "B", "C"]);
    invalid["humans"] = json!(3);
    db.call(invalid, false);
    let mut state = db.call(new("play", false), true);
    for rev in 1..=22 {
        let id = if rev <= 2 {
            json!("pass")
        } else {
            state["state"]["game"]["actions"][0]["id"].clone()
        };
        state = db.call(json!({"op":"act","game":"play","id":id,
            "token":format!("act{rev}"),"rev":rev}), true);
    }
    assert_eq!(state["state"]["final_trick"]["cards"].as_array().unwrap().len(), 2);
    assert_eq!(db.call(json!({"op":"replay","game":"play"}), true)["verified"], 23);
    db.call(new("manual", true), true);
    let card = |seat: usize, card: u8, rev: usize| json!({"op":"event","game":"manual","rev":rev,
        "token":format!("card{rev}"),"event":{"type":"card","kind":"play","suit":3,"seat":seat,"card":card}});
    db.call(card(1, 24, 1), false);
    db.call(card(0, 7, 1), true);
    let result = db.call(card(1, 24, 2), true);
    assert_eq!(result["state"]["draft"][2], json!({"type":"winner","seat":1,"auto":true}));
    db.call(card(0, 6, 3), false);
    let mut entry = json!({"op":"record","game":"manual","token":"record","rev":3,"penalties":[0,0],
        "row":{"kind":"play","level":6,"suit":3,"declarer":0,"tricks":[10,0],"whist":[1],
        "finish":"played","multiplier":1}});
    db.call(entry.clone(), false);
    entry["row"]["tricks"] = json!([6,4]);
    db.call(entry, true);
    assert_eq!(db.call(json!({"op":"replay","game":"manual"}), true)["verified"], 4);
}
