//! Private stdin adapter for the loopback prototype. No TCP or user data paths.
use preferans_engine::api::dispatch;
use preferans_engine::model::{Rules, ONLINE_RULES_VERSION};
use serde_json::{json, Value};
use std::io::{self, Read};

fn sochi_rules(target: &Value) -> Result<Value, Box<dyn std::error::Error>> {
    let mut rules = Rules::preset("sochi");
    rules.target = serde_json::from_value(target.clone())?;
    rules.validate()?;
    Ok(serde_json::to_value(rules)?)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if !std::path::Path::new(".local-table").is_file() {
        return Err("Missing temporary table directory".into());
    }
    let mut request = String::new();
    io::stdin().take(65537).read_to_string(&mut request)?;
    let value: Value = serde_json::from_str(&request)?;
    let op = value["op"].as_str().ok_or("Missing operation")?;
    if !matches!(
        op,
        "rules" | "new" | "table" | "act" | "next" | "online_end" | "online_round"
    ) || request.len() > 65536
    {
        return Err("Invalid operation".into());
    }
    // Validate before dispatch opens SQLite, even for retries and reads.
    if value["engine"] != env!("CARGO_PKG_VERSION")
        || value["rules_version"] != ONLINE_RULES_VERSION
    {
        return Err("Incompatible engine or online rules".into());
    }
    if op != "new" && value.get("rules").is_some() {
        return Err("Rules can only be supplied at game creation".into());
    }
    if op == "rules" {
        let result = json!({
            "ok": true, "rev": 1, "engine": env!("CARGO_PKG_VERSION"),
            "rules_version": ONLINE_RULES_VERSION, "rules": sochi_rules(&value["target"])?
        });
        println!("{result}");
        return Ok(());
    }
    // Only the private room bridge creates a game governed by the server's ballots.
    if op == "new" {
        if value["rules"] != sochi_rules(&value["rules"]["target"])? {
            return Err("Missing or altered online conditions".into());
        }
        let mut creation = value.clone();
        creation["online"] = json!(true);
        request = creation.to_string();
    }
    let reply: Value = serde_json::from_str(&dispatch(".".into(), request))?;
    if reply["ok"] != true {
        println!("{}", json!({"ok":false}));
        return Ok(());
    }
    // Mutations return the actor's snapshot internally. Only a separate, seat-specific
    // read may return any cards. Never forward diagnostics, history or the raw session.
    let mut result = json!({"ok":true,"rev":reply["rev"]});
    if op == "table" {
        let s = &reply["state"];
        if s["viewer"].as_u64().is_none() || s["viewer"] != value["seat"] {
            return Err("Wrong seat".into());
        }
        let mut game = Value::Null;
        if let Some(fields) = s["game"].as_object() {
            for name in [
                "phase",
                "title",
                "actor",
                "playing",
                "actions",
                "hand",
                "tricks",
                "table",
                "last",
                "last_winner",
                "open",
                "kitty",
                "trump",
                "contract",
                "declarer",
                "bids",
                "whist",
                "lead",
                "proposed",
            ] {
                game[name] = fields.get(name).ok_or("Missing seat field")?.clone();
            }
        } else if !s["game"].is_null() {
            return Err("Missing seat game".into());
        }
        // Keep the seat projection small and independent of the private journal.
        // Only a completed trick is public. Do not copy the full session here.
        let mut state = json!({"seat":s["viewer"], "game":game});
        for key in [
            "viewer", "names", "humans", "mode", "active", "deal", "dealer", "rules", "ledger",
            "balances", "total", "audited", "closed",
        ] {
            state[key] = s.get(key).ok_or("Missing public table field")?.clone();
        }
        if let Some(trick) = s.get("final_trick") {
            state["final_trick"] = trick.clone();
        }
        result["state"] = state;
    }
    println!("{result}");
    Ok(())
}
