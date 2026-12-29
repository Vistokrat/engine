use preferans_engine::{api::dispatch, inspect};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{fs, path::PathBuf, process::Command};

struct Fixture(PathBuf);
impl Fixture {
    fn new(name: &str) -> Self {
        let path = PathBuf::from("target").join(format!("storage-{name}-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let db = Self(path);
        db.ok(
            json!({"op":"new","names":["SensitiveName","B","C"],"manual":true,"humans":3,"dealer":2,
           "rules":{"profile":"sochi"},"token":"create","rev":0}),
        );
        db
    }
    fn path(&self) -> PathBuf {
        self.0.join("preferans.sqlite")
    }
    fn call(&self, mut cmd: Value) -> Value {
        cmd["game"] = json!("test");
        serde_json::from_str(&dispatch(self.0.to_str().unwrap().into(), cmd.to_string())).unwrap()
    }
    fn ok(&self, cmd: Value) -> Value {
        let r = self.call(cmd);
        assert_eq!(r["ok"], true, "{r}");
        r
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_file(self.path()).unwrap();
        fs::remove_dir(&self.0).unwrap();
    }
}

fn six(rev: i64) -> Value {
    json!({"op":"record","rev":rev,"token":format!("six-{rev}"),"penalties":[0,0,0],
       "row":{"kind":"play","declarer":0,"whist":[1,2],"finish":"played","level":6,
          "multiplier":1,"tricks":[6,2,2],"suit":3}})
}

#[test]
fn preview_duplicate_stale_correction_and_switch() {
    let db = Fixture::new("edit");
    let mut preview = six(1);
    preview["preview"] = json!(true);
    assert_eq!(
        db.ok(preview)["preview"]["balances"],
        json!([640, -320, -320])
    );
    assert_eq!(db.ok(json!({"op":"load"}))["rev"], 1);
    let first = db.ok(six(1));
    assert_eq!(first["state"], db.ok(six(1))["state"]);
    let mut invalid = six(1);
    invalid["row"]["tricks"] = json!([6, 3, 2]);
    assert_eq!(db.call(invalid.clone())["ok"], false);
    invalid["token"] = json!("stale");
    assert_eq!(db.call(invalid.clone())["ok"], false);
    invalid["rev"] = json!(2);
    assert_eq!(db.call(invalid)["ok"], false);
    assert_eq!(db.ok(json!({"op":"load"}))["state"], first["state"]);
    let second = db.ok(six(2));
    let mut correction = six(3);
    correction["op"] = json!("correct");
    correction["index"] = json!(0);
    correction["row"]["tricks"] = json!([6, 4, 1]);
    assert_eq!(db.call(correction.clone())["ok"], false);
    assert_eq!(db.ok(json!({"op":"load"}))["state"], second["state"]);
    correction["row"]["tricks"] = json!([6, 4, 0]);
    let fixed = db.ok(correction);
    assert_eq!(
        fixed["state"]["ledger"]["whists"],
        json!([[0, 0, 0], [24, 0, 0], [8, 0, 0]])
    );
    assert_eq!(fixed["state"]["balances"], json!([1280, -160, -1120]));
    db.ok(json!({"op":"switch","rev":4,"token":"different","rules":{"profile":"peter"}}));
    assert_eq!(db.ok(six(5))["state"]["total"], json!([2560, -800, -1760]));
    assert_eq!(db.ok(json!({"op":"replay"}))["verified"], 6);
}

#[test]
fn corrupt_event_or_snapshot_is_located_and_logs_are_private() {
    let db = Fixture::new("corrupt");
    db.ok(six(1));
    let conn = Connection::open(db.path()).unwrap();
    let before = fs::read(db.path()).unwrap();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_inspect"))
            .arg(db.path())
            .arg("test")
            .output()
            .unwrap()
    };
    assert!(run().status.success());
    assert_eq!(fs::read(db.path()).unwrap(), before);
    conn.execute("UPDATE events SET digest='damaged' WHERE rev=2", [])
        .unwrap();
    let failed = run();
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("шаге 2"));
    let r = db.call(json!({"op":"replay"}));
    assert_eq!(r["ok"], false);
    assert!(r["error"].as_str().unwrap().contains("шаге 2"));
    let logs = inspect(&db.path(), None).unwrap();
    assert_eq!(logs["traces"][0]["status"], "rejected");
    assert!(logs["traces"][0]["reason"]
        .as_str()
        .unwrap()
        .starts_with("E-"));
    for secret in ["SensitiveName", "seed", "tricks", "declarer", "penalties"] {
        assert!(!logs.to_string().contains(secret));
    }
    conn.execute("UPDATE games SET snapshot='broken'", [])
        .unwrap();
    assert_eq!(db.call(json!({"op":"load"}))["ok"], false);
    assert_eq!(
        db.ok(json!({"op":"catalog"}))["games"][0]["profile"],
        "broken"
    );
}

#[test]
fn card_entry_trump_auto_winner_and_atomic_undo() {
    let db = Fixture::new("cards");
    let play = |rev, seat, id| {
        json!({"op":"event","rev":rev,"token":format!("card-{rev}"),
      "event":{"type":"card","kind":"play","suit":3,"seat":seat,"card":id}})
    };
    assert_eq!(db.call(play(1, 1, 7))["ok"], false);
    db.ok(play(1, 0, 7));
    assert_eq!(db.call(play(2, 1, 7))["ok"], false);
    db.ok(play(2, 1, 15));
    let w = db.ok(play(3, 2, 24));
    assert_eq!(
        w["state"]["draft"][3],
        json!({"type":"winner","seat":2,"auto":true})
    );
    assert_eq!(db.call(play(4, 0, 2))["ok"], false);
    let undo = db.ok(json!({"op":"undo","rev":4,"token":"back"}));
    assert_eq!(undo["state"]["draft"].as_array().unwrap().len(), 2);
    assert_eq!(db.ok(play(5, 2, 1))["state"]["draft"][3]["seat"], 0);
    let mut mismatch=six(6);
    mismatch["row"]["suit"]=json!(4);
    assert_eq!(db.call(mismatch)["ok"],false);
    assert_eq!(db.ok(json!({"op":"replay"}))["verified"], 6);
}

#[test]
fn paper_import_rejects_self_credit_and_keeps_carry_after_edit() {
    let db = Fixture::new("paper");
    let mut cmd = json!({"op":"import","token":"paper","rev":1,"pool":[0,4,0],"mountain":[2,0,0],
         "whists":[[1,0,0],[0,0,0],[0,0,0]]});
    assert_eq!(db.call(cmd.clone())["ok"], false);
    cmd["whists"][0][0] = json!(0);
    db.ok(cmd);
    db.ok(six(2));
    let mut edit = six(3);
    edit["op"] = json!("correct");
    edit["index"] = json!(0);
    let result = db.ok(edit);
    assert_eq!(result["state"]["ledger"]["pool"], json!([4, 4, 0]));
    assert_eq!(result["state"]["ledger"]["mountain"], json!([2, 0, 0]));
    assert_eq!(db.ok(json!({"op":"replay"}))["verified"], 4);
}

#[test]
fn live_table_ruling_preserves_the_dealer_and_audits_the_void() {
    let db = Fixture::new("void");
    let mut cancel = json!({"op":"record","rev":1,"token":"void","row":{
        "kind":"redeal","finish":"void","tricks":[0,0,0],"multiplier":1},"penalties":[0,0,0]});
    assert_eq!(db.call(cancel.clone())["ok"], false);
    assert_eq!(
        db.call(json!({"op":"event","rev":1,"token":"bid","event":{
        "type":"bid","seat":1,"label":"Пас"}}))["ok"],
        false
    );
    db.ok(json!({"op":"event","rev":1,"token":"ruling","event":{
        "type":"ruling","seat":0,"label":"Стол решил пересдать карты"}}));
    cancel["rev"] = json!(2);
    let response = db.ok(cancel);
    assert_eq!(response["state"]["dealer"], 2);
    assert_eq!(response["state"]["deal"], 2);
    assert_eq!(response["state"]["balances"], json!([0, 0, 0]));
    assert_eq!(db.ok(json!({"op":"replay"}))["verified"], 3);
}
