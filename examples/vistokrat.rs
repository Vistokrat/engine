//! A desktop debug target for the same dispatch path used by the app.
use preferans_engine::api::dispatch;
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

fn exercise(root: &str) -> Result<(), String> {
    let send = |mut command: Value| -> Result<Value, String> {
        command["game"] = json!("local-demo");
        let response = dispatch(root.into(), command.to_string());
        serde_json::from_str(&response).map_err(|e| e.to_string())
    };
    let accept = |command| {
        let result = send(command)?;
        if result["ok"] != true {
            return Err(format!(
                "Engine refused a valid command: {}",
                result["error"]
            ));
        }
        Ok(result)
    };
    accept(json!({
        "op":"new", "token":"start", "rev":0, "manual":false,
        "rules":{"profile":"sochi","target":10}, "names":["A","B","C"],
        "humans":3, "dealer":0
    }))?;
    let act = |rev: u64, id: &str| {
        accept(json!({"op":"act","rev":rev,"token":format!("step-{rev}"),"id":id}))
    };
    act(1, "bid:0")?;
    act(2, "pass")?;
    act(3, "pass")?;
    let taken = act(4, "take")?;
    let hand = &taken["state"]["game"]["hand"];
    if hand.as_array().map(Vec::len) != Some(12) {
        return Err("Missing declarer's hand after taking the kitty".into());
    }
    act(5, &format!("discard:{}:{}", hand[0], hand[1]))?;
    act(6, "order:1")?;
    act(7, "pass")?;
    let result = act(8, "pass")?;
    let balances = &result["state"]["balances"];
    if !result["state"]["game"].is_null()
        || balances.as_array().map(Vec::len) != Some(3)
        || balances == &json!([0, 0, 0])
    {
        return Err("Expected a scored deal".into());
    }
    println!("Vistokrat | Sochi | deal complete | balances (engine units) {balances}");
    accept(json!({"op":"next","rev":9,"token":"next"}))?;
    let before = accept(json!({"op":"load"}))?;
    if before["rev"] != 10 || before["state"]["balances"] != *balances {
        return Err("Second deal did not preserve the score".into());
    }
    let bad = send(json!({"op":"act","rev":10,"token":"too-early","id":"card:0"}))?;
    if bad["ok"] != false || bad["error"] != "Недопустимое действие для этой руки или фазы"
    {
        return Err("Expected rejection of a card played during bidding".into());
    }
    let after = accept(json!({"op":"load"}))?;
    // The top-level diagnostic trace has a new elapsed time on every load.
    if after["rev"] != before["rev"]
        || after["state"] != before["state"]
        || accept(json!({"op":"replay"}))?["verified"] != 10
    {
        return Err("A rejected move changed the state or the journal".into());
    }
    println!("Rejected illegal move | state and score unchanged | replay OK");
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let target = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target");
    fs::create_dir_all(&target)?;
    let dir = target.join(format!("vistokrat-smoke-{}", std::process::id()));
    let root = dir.to_str().ok_or("Non-UTF8 test directory")?;
    // Refuse to open any existing DB, even from a crashed previous run.
    fs::create_dir(&dir)?;
    let result = exercise(root);
    let db = dir.join("preferans.sqlite");
    if db.try_exists()? {
        fs::remove_file(db)?;
    }
    fs::remove_dir(dir)?;
    Ok(result?)
}
