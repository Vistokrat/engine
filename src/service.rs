use crate::{
    model::{Rules, PROFILES},
    session::{canonical_bid_label, field, Check, CloseAgreement, Session},
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use std::{
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const VERSION: i64 = 1;
mod study;
fn db<T>(r: rusqlite::Result<T>) -> Check<T> {
    r.map_err(|e| format!("Ошибка SQLite ({:?})", e.sqlite_error_code()))
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
fn open(directory: &str) -> Check<Connection> {
    if directory.is_empty() || !Path::new(directory).is_dir() {
        return Err("Нет каталога приложения".into());
    }
    let con = db(Connection::open(
        Path::new(directory).join("preferans.sqlite"),
    ))?;
    db(con.busy_timeout(Duration::from_secs(3)))?;
    db(con.execute_batch("
 PRAGMA foreign_keys=ON;
 PRAGMA synchronous=FULL;
 CREATE TABLE IF NOT EXISTS players (slot INTEGER PRIMARY KEY CHECK(slot=1), doc TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS games (
   id TEXT PRIMARY KEY, rev INTEGER NOT NULL, snapshot TEXT NOT NULL, updated INTEGER NOT NULL,
   checksum TEXT NOT NULL, version INTEGER NOT NULL);
 CREATE TABLE IF NOT EXISTS events (
   game TEXT NOT NULL REFERENCES games(id), rev INTEGER NOT NULL, token TEXT NOT NULL, seed TEXT NOT NULL,
   command TEXT NOT NULL, digest TEXT NOT NULL, PRIMARY KEY(game,rev), UNIQUE(game,token));
 CREATE TABLE IF NOT EXISTS traces (
   id INTEGER PRIMARY KEY, ts INTEGER NOT NULL, game TEXT NOT NULL, token TEXT NOT NULL,
   rev INTEGER NOT NULL, op TEXT NOT NULL, status TEXT NOT NULL, elapsed_us INTEGER NOT NULL,
   phase TEXT NOT NULL, deal INTEGER NOT NULL, reason TEXT NOT NULL DEFAULT '');
 "))?;
    if !db(con.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('traces') WHERE name='reason')",
        [],
        |row| row.get::<_, bool>(0),
    ))? {
        db(con.execute_batch("ALTER TABLE traces ADD COLUMN reason TEXT NOT NULL DEFAULT ''"))?;
    }
    Ok(con)
}
fn key(v: &Value, k: &str) -> Check<String> {
    let id: String = field(v, k)?;
    if !(1..=64).contains(&id.len())
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return Err("Недопустимый идентификатор".into());
    }
    Ok(id)
}
fn serialize(s: &Session) -> Check<String> {
    serde_json::to_string(s).map_err(|_| "Ошибка сохранения".into())
}
fn checksum(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex().to_string()
}
fn recover(text: String, hash: String, version: i64) -> Check<Session> {
    if version != VERSION {
        return Err("Несовместимая версия сохранения".into());
    }
    if checksum(&text) != hash {
        return Err("Контрольная сумма сохранения не совпадает".into());
    }
    let session: Session = serde_json::from_str(&text).map_err(|_| "Повреждено сохранение")?;
    session.rules.validate()?;
    session.ledger.validate(session.names.len())?;
    Ok(session)
}
fn load(con: &Connection, id: &str) -> Check<(Session, i64)> {
    let (text, hash, rev, version) = db(con.query_row(
        "SELECT snapshot,checksum,rev,version FROM games WHERE id=?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    ))?;
    Ok((recover(text, hash, version)?, rev))
}
#[derive(serde::Serialize)]
struct Summary {
    owner: String,
    id: String,
    rev: i64,
    updated: i64,
    manual: bool,
    deal: i64,
    closed: bool,
    between_deals: bool,
    surrendered: bool,
    profile: String,
}

fn summaries(con: &Connection) -> Check<Vec<Summary>> {
    let mut q = db(con.prepare(
        "SELECT id, rev, updated,
                coalesce(json_extract(doc,'$.manual'),0),
                coalesce(json_extract(doc,'$.deal'),0),
                coalesce(json_extract(doc,'$.closed'),0),
                coalesce(json_extract(doc,'$.surrendered'),0),
                coalesce(json_extract(doc,'$.rules.profile'),'broken'),
                coalesce(json_extract(doc,'$.owner'),'main'),
                json_extract(doc,'$.game') IS NULL
         FROM (SELECT *, CASE WHEN json_valid(snapshot) THEN snapshot ELSE '{}' END doc FROM games)
         ORDER BY updated DESC",
    ))?;
    let rows = db(q.query_map([], |r| {
        let manual: bool = r.get(3)?;
        let deal: i64 = r.get(4)?;
        let closed: bool = r.get(5)?;
        Ok(Summary {
            owner: r.get(8)?,
            id: r.get(0)?,
            rev: r.get(1)?,
            updated: r.get(2)?,
            manual,
            deal,
            closed,
            between_deals: !manual && !closed && deal > 0 && r.get::<_, bool>(9)?,
            surrendered: r.get(6)?,
            profile: r.get(7)?,
        })
    }))?;
    db(rows.collect())
}

fn closed_digest(games: &[Summary]) -> Check<String> {
    let mut closed: Vec<_> = games
        .iter()
        .filter(|g| g.closed)
        .map(|g| (&g.id, g.rev))
        .collect();
    closed.sort_unstable();
    let canonical = serde_json::to_string(&closed).map_err(|_| "Ошибка чтения истории")?;
    Ok(checksum(&canonical))
}

fn owned(con:&Connection, owner:&str) -> Check<Vec<Summary>> {
    Ok(summaries(con)?.into_iter().filter(|s|s.owner==owner).collect())
}
fn catalog(con: &Connection) -> Check<Value> {
    let doc:Option<String>=db(con.query_row("SELECT doc FROM players WHERE slot=1",[],|r|r.get(0)).optional())?;
    let players:Value=doc.map(|s|serde_json::from_str(&s)).transpose().map_err(|_|"Не удалось прочитать профили")?.unwrap_or(Value::Null);
    let games = owned(con,players["selected"].as_str().unwrap_or("main"))?;
    let hard = crate::session::convention(&json!({"rules":{"profile":"peter","hard":true}}))?;
    Ok(json!({"players":players,"games":games,"closed_digest":closed_digest(&games)?,
        "profiles":PROFILES.map(Rules::preset),"version":VERSION,
        "variants":{"peterHard":hard,"clubFourProgress":[2,4,6,8]}}))
}

fn remove_games(con: &mut Connection, v: &Value) -> Check<Value> {
    if v["confirmed"] != true || v.get("preview").is_some_and(|p| p != false) {
        return Err("Подтвердите удаление".into());
    }
    let tx = db(con.transaction_with_behavior(TransactionBehavior::Immediate))?;
    let clear_history = v["op"] == "clear_history";
    let selected: Vec<(String, i64)> = if clear_history {
        let expected: String = field(v, "closed_digest")?;
        let games = owned(&tx,v["owner"].as_str().unwrap_or("main"))?;
        if expected != closed_digest(&games)? {
            return Err("История изменилась. Обновите список партий".into());
        }
        games
            .into_iter()
            .filter(|g| g.closed)
            .map(|g| (g.id, g.rev))
            .collect()
    } else {
        vec![(key(v, "game")?, field(v, "rev")?)]
    };
    if selected.is_empty() {
        return Err("Нет завершённых партий".into());
    }
    for (id, expected) in &selected {
        let (s, rev) = load(&tx, id)?;
        if rev != *expected || s.closed != clear_history {
            return Err("Партия изменилась. Обновите список партий".into());
        }
        db(tx.execute("DELETE FROM events WHERE game=?1", [id]))?;
        db(tx.execute("DELETE FROM traces WHERE game=?1", [id]))?;
        if db(tx.execute("DELETE FROM games WHERE id=?1 AND rev=?2", params![id, rev]))? != 1 {
            return Err("Не удалось удалить партию".into());
        }
    }
    db(tx.commit())?;
    Ok(json!({"removed":selected.len()}))
}
fn trace_list(con: &Connection) -> Check<Value> {
    let mut q=db(con.prepare("SELECT ts,game,token,rev,op,status,elapsed_us,phase,deal,reason FROM traces ORDER BY id DESC LIMIT 200"))?;
    let rows=db(q.query_map([],|r|Ok(json!({"ts":r.get::<_,i64>(0)?,"game":r.get::<_,String>(1)?,"token":r.get::<_,String>(2)?,"rev":r.get::<_,i64>(3)?,"op":r.get::<_,String>(4)?,"status":r.get::<_,String>(5)?,"us":r.get::<_,i64>(6)?,"phase":r.get::<_,String>(7)?,"deal":r.get::<_,i64>(8)?,"reason":r.get::<_,String>(9)?}))))?;
    let traces: Vec<_> = db(rows.collect())?;
    Ok(json!({"traces":traces,"schema":VERSION,"engine":env!("CARGO_PKG_VERSION")}))
}
fn replay(con: &Connection, id: &str) -> Check<Value> {
    checked_history(con,id,|_,_,_|Ok(()))
}
fn checked_history(con:&Connection,id:&str,mut before:impl FnMut(&Session,&Value,&Session)->Check<()>) -> Check<Value> {
    let (last, rev) = load(con, id)?;
    let mut q = db(
        con.prepare("SELECT rev,command,seed,digest,token FROM events WHERE game=?1 ORDER BY rev")
    )?;
    let mut rows = db(q.query([id]))?;
    let mut replayed: Option<Session> = None;
    let mut pos = 0;
    while let Some(row) = db(rows.next())? {
        pos += 1;
        let mismatch = || format!("Повтор расходится на шаге {pos}");
        if db(row.get::<_, i64>(0))? != pos {
            return Err(mismatch());
        }
        let cmd: Value =
            serde_json::from_str(&db(row.get::<_, String>(1))?).map_err(|_| mismatch())?;
        if cmd["game"] != id
            || cmd["rev"] != pos - 1
            || cmd["token"] != db(row.get::<_, String>(4))?
            || cmd["preview"] == true
        {
            return Err(mismatch());
        }
        let seed = db(row.get::<_, String>(2))?
            .parse::<u64>()
            .map_err(|_| mismatch())?;
        if let Some(s) = replayed.as_mut() {
            before(s,&cmd,&last)?;
            s.replay_change(&cmd, seed).map_err(|_| mismatch())?;
        } else if cmd["op"] == "new" {
            replayed = Some(Session::create_inner(&cmd, seed, true).map_err(|_| mismatch())?);
        } else {
            return Err(mismatch());
        }
        let snapshot = serialize(replayed.as_ref().ok_or_else(mismatch)?)?;
        if checksum(&snapshot) != db(row.get::<_, String>(3))? {
            return Err(mismatch());
        }
    }
    if pos != rev || serialize(&last)? != serialize(&replayed.ok_or("Нет событий")?)? {
        return Err(format!("Повтор не совпал с сохранением на шаге {pos}"));
    }
    Ok(json!({"verified":pos,"game":id,"rev":rev}))
}
/// Inspection never creates a save or writes a trace to the source file.
pub fn inspect(path: &Path, id: Option<&str>) -> Check<Value> {
    let mut con = db(Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ))?;
    let tx = db(con.transaction())?;
    if let Some(game) = id {
        replay(&tx, game)
    } else {
        trace_list(&tx)
    }
}
fn run(con: &mut Connection, v: &Value) -> Check<Value> {
    let op = v["op"].as_str().ok_or("Укажите действие")?;
    match op {
        "players" => {
            let selected=key(&v["players"],"selected")?;
            let items=v["players"]["items"].as_object().ok_or("Нет списка игроков")?;
            if !items.contains_key(&selected) || !items.contains_key("main") || items.len()>32
                || items.iter().any(|(id,item)|id.is_empty() || id.len()>64 || !id.bytes().all(|b|b.is_ascii_alphanumeric())
                  || !item["name"].as_str().is_some_and(|s| !s.trim().is_empty() && s.chars().count()<=24 && !s.chars().any(char::is_control))) {
                return Err("Проверьте список игроков".into());
            }
            db(con.execute("INSERT OR REPLACE INTO players(slot,doc) VALUES(1,?)",[v["players"].to_string()]))?;
            return Ok(json!({"saved":true}));
        }
        "statistics" => return study::statistics(con,&key(v,"owner")?),
        "study" | "practice" | "practice_end" => return study::run_study(con,v),
        "peek" => return Err("Обновите приложение для подглядывания".into()),
        "catalog" => return catalog(con),
        "logs" => return trace_list(con),
        "clear_history" | "cancel" => return remove_games(con, v),
        _ => (),
    }
    let id = key(v, "game")?;
    let tx = db(con.transaction_with_behavior(TransactionBehavior::Immediate))?;
    if op == "replay" {
        return replay(&tx, &id);
    }
    let issue = |s: &Session, rev: i64| -> Check<Value> {
        Ok(json!({"game":id,"rev":rev,"state":s.view()?}))
    };
    if op == "load" {
        let (s, rev) = load(&tx, &id)?;
        return issue(&s, rev);
    }
    if op == "table" {
        let (s, rev) = load(&tx, &id)?;
        let seat: usize = field(v, "seat")?;
        if !s.can_view_seat(seat) {
            return Err("Место недоступно".into());
        }
        let mut state = s.view()?;
        state["game"] = s
            .game
            .as_ref()
            .map(|g| g.view_for(seat))
            .unwrap_or(Value::Null);
        state["viewer"] = json!(seat);
        return Ok(json!({"rev":rev,"state":state}));
    }
    let token = key(v, "token")?;
    let expected: i64 = field(v, "rev")?;
    // Stamp the rules in new events only. Replayed 0.1.3 commands have no marker.
    let original = v;
    let mut stamped;
    let v = if matches!(op, "new" | "switch" | "next") {
        stamped = v.clone();
        if op != "next" && v["rules"].is_object() {
            stamped["rules"]["book_014"] = json!(true);
        }
        stamped["revised_deal"] = json!(true);
        &stamped
    } else if op == "event" && v["event"]["type"] == "bid" {
        let label = v["event"]["label"].as_str().ok_or("Укажите краткое действие")?;
        stamped = v.clone();
        stamped["event"]["label"] = json!(canonical_bid_label(label)?);
        stamped["canonical_bid"] = json!(true);
        &stamped
    } else if matches!(op, "act" | "timeout") && v.get("elapsed_ms").is_some() {
        stamped = v.clone();
        stamped["explicit_consent"] = json!(true);
        &stamped
    } else { v };
    let command = v.to_string();
    let duplicate: Option<String> = db(tx
        .query_row(
            "SELECT command FROM events WHERE game=? AND token=?",
            params![id, token],
            |r| r.get(0),
        )
        .optional())?;
    if let Some(old) = duplicate {
        if old != command && old != original.to_string() {
            // Before revised_deal, a retried new/switch command could already
            // have a server-stamped book_014 even if the request omitted it.
            let mut older = v.clone();
            if !matches!(op, "new" | "switch")
                || older.as_object_mut().and_then(|v| v.remove("revised_deal")).is_none()
                || old != older.to_string()
            {
                return Err("Идентификатор действия уже использован".into());
            }
        }
        let (s, rev) = load(&tx, &id)?;
        return issue(&s, rev);
    }
    let seed: u64 = db(tx.query_row("SELECT random()", [], |r| r.get::<_, i64>(0)))? as u64;
    let (s, revision) = if op == "new" {
        if expected != 0
            || db(tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM games WHERE id=?)",
                [&id],
                |r| r.get::<_, bool>(0),
            ))?
        {
            return Err("Партия уже создана".into());
        }
        (Session::create(v, seed)?, 1)
    } else {
        let (mut current, rev) = load(&tx, &id)?;
        if expected != rev {
            return Err("Версия устарела. Откройте партию заново".into());
        }
        current.change(v, seed)?;
        (current, rev + 1)
    };
    let response = issue(&s, revision)?;
    if v["preview"] == true {
        if !matches!(op, "record" | "correct" | "import" | "switch" | "close") {
            return Err("Нет режима просмотра".into());
        }
        return Ok(json!({"preview":response["state"],"rev":expected}));
    }
    let snapshot = serialize(&s)?;
    let digest = checksum(&snapshot);
    db(tx.execute("INSERT INTO games(id,rev,snapshot,updated,checksum,version) VALUES(?,?,?,?,?,?)
 ON CONFLICT(id) DO UPDATE SET rev=excluded.rev,snapshot=excluded.snapshot,updated=excluded.updated,checksum=excluded.checksum",
 params![id,revision,snapshot,now(),digest,VERSION]))?;
    db(tx.execute(
        "INSERT INTO events(game,rev,token,seed,command,digest) VALUES(?,?,?,?,?,?)",
        params![id, revision, token, seed.to_string(), command, digest],
    ))?;
    db(tx.commit())?;
    Ok(response)
}
// A nearby game starts with the host dealing and an empty ledger. A guest
// replays only the public results locally. Checkpoints never come from the peer.
fn audit_rounds(input: &Value, rules: &Rules, claimed: &crate::score::Ledger) -> Check<Value> {
    use crate::{model::Context, score::Ledger};
    let n = claimed.pool.len();
    let (mut expected, mut dealer): (Ledger, usize) = match input.get("checkpoint") {
        None => (Ledger::new(n), 0),
        Some(previous) => (field(previous, "ledger")?, field(previous, "dealer")?),
    };
    expected.validate(n)?;
    let rows = input["rounds"].as_array().ok_or("Нет результатов сдач")?;
    let prior = match input["checkpoint"].get("deals") {
        Some(_) => field::<usize>(&input["checkpoint"], "deals")?,
        None => 0,
    };
    let deals = prior.checked_add(rows.len()).ok_or("Проверьте число сдач")?;
    if dealer >= n || rows.len() > 64 {
        return Err("Проверьте порядок сдач".into());
    }
    let mut explanations = Vec::with_capacity(rows.len());
    for row in rows {
        if expected.complete(rules) || row["dealer"] != dealer {
            return Err("Нарушена очередь сдающих".into());
        }
        let c = Context::arrange(rules.clone(), n, n, dealer, expected.stage);
        let result = field(row, "result")?;
        explanations.push(expected.record(&c, &result)?);
        dealer = c.next_dealer(result.kind == "pass");
    }
    if input["more"] == true {
        return Ok(json!({"ok":true,"notes":explanations,
            "checkpoint":{"ledger":expected,"dealer":dealer,"deals":deals}}));
    }
    let agreed = input.get("close_agreement").is_some();
    if agreed {
        if input.get("game") != Some(&Value::Null) {
            return Err("Сначала завершите сдачу".into());
        }
        let agreement: CloseAgreement = field(input, "close_agreement")?;
        agreement.validate(rules, n, field(input, "humans")?, deals, field(input, "deal")?)?;
    }
    if expected != *claimed
        || input["dealer"] != dealer
        || input["closed"] != (agreed || expected.complete(rules))
    {
        return Err("Запись не совпадает с результатами сыгранных сдач".into());
    }
    Ok(json!({"ok":true,"audited":true,"notes":explanations}))
}

fn handle(directory: &str, request: &str) -> Check<Value> {
    let start = Instant::now();
    if request.len() > 65536 {
        return Err("Слишком большой запрос".into());
    }
    let parsed: Result<Value, _> = serde_json::from_str(request);
    // Guest-side arithmetic check. This path neither opens the game database
    // nor accepts a game operation or a SQL statement from the remote phone.
    if let Ok(input) = &parsed {
        if input["op"] == "compatibility" {
            return Ok(json!({
                "ok": true,
                "engine": env!("CARGO_PKG_VERSION"),
                "rules_version": crate::model::ONLINE_RULES_VERSION
            }));
        }
        if input["op"] == "audit_table" {
            let rules: Rules = field(input, "rules")?;
            let ledger: crate::score::Ledger = field(input, "ledger")?;
            let balances: Vec<i64> = field(input, "balances")?;
            ledger.audit(&rules, &balances)?;
            if input.get("rounds").is_some() || input.get("close_agreement").is_some() {
                return audit_rounds(input, &rules, &ledger);
            }
            return Ok(json!({"ok":true,"audited":true}));
        }
    }
    let mut con = open(directory)?;
    let v = parsed.as_ref().ok().cloned().unwrap_or_default();
    let result = if parsed.is_err() {
        Err("Повреждённый запрос".into())
    } else if (v["online"] == true || matches!(v["op"].as_str(), Some("online_end" | "online_round")))
        && !Path::new(directory).join(".local-table").is_file()
    {
        Err("Нужен сервер онлайн-игры".into())
    } else {
        run(&mut con, &v)
    };
    let token = key(&v, "token").unwrap_or_default();
    let id = key(&v, "game").unwrap_or_default();
    let op = match v["op"].as_str() {
        Some(
            s @ ("catalog" | "players" | "statistics" | "study" | "practice" | "practice_end" | "load" | "table" | "logs" | "replay" | "new" | "switch" | "act"
            | "bot" | "next" | "close" | "import" | "record" | "event" | "correct" | "undo"
            | "surrender" | "clear_history" | "cancel" | "timeout" | "clock_save"
            | "online_end" | "online_round"
            | "peek_start" | "peek_finish" | "peek"),
        ) => s,
        _ => "unknown",
    };
    let mut answer = match result {
        Ok(mut value) => {
            value["ok"] = json!(true);
            value
        }
        Err(err) => json!({"ok":false,"error":err}),
    };
    let view = if answer["preview"].is_object() {
        &answer["preview"]
    } else {
        &answer["state"]
    };
    let fallback = if !id.is_empty() && view.is_null() {
        load(&con, &id)
            .ok()
            .and_then(|(s, _)| s.view().ok())
            .unwrap_or_default()
    } else {
        Value::Null
    };
    let state = if view.is_null() { &fallback } else { view };
    let phase = state["game"]["phase"]
        .as_str()
        .or_else(|| state["mode"].as_str())
        .unwrap_or("-");
    let deal = state["deal"].as_i64().unwrap_or(0);
    let reason = answer["error"]
        .as_str()
        .map(|message| format!("E-{}", &checksum(message)[..10]))
        .unwrap_or_default();
    let rev = answer["rev"]
        .as_i64()
        .or_else(|| v["rev"].as_i64())
        .unwrap_or(0);
    let status = if answer["ok"] == false {
        "rejected"
    } else if v["preview"] == true {
        "preview"
    } else {
        "ok"
    };
    let elapsed = start.elapsed().as_micros() as i64;
    // A concurrent command may finish logging after a cancellation has committed.
    let logged = con
        .execute(
            "INSERT INTO traces(ts,game,token,rev,op,status,elapsed_us,phase,deal,reason)
        SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9,?10
        WHERE ?2='' OR EXISTS(SELECT 1 FROM games WHERE id=?2)",
            params![
                now(),
                id,
                token,
                rev,
                op,
                status,
                elapsed,
                phase,
                deal,
                reason
            ],
        )
        .and_then(|_| {
            con.execute(
                "DELETE FROM traces WHERE id <= (SELECT max(id) FROM traces)-2000",
                [],
            )
        });
    if logged.is_err() {
        answer["warning"] = json!("Не удалось записать диагностику")
    }
    answer["trace"] =
        json!({"token":token,"us":elapsed,"op":op,"rev":rev,"status":status,"reason":reason});
    Ok(answer)
}
pub fn execute(directory: String, request: String) -> String {
    match std::panic::catch_unwind(||handle(&directory,&request)){
   Ok(Ok(value))=>value.to_string(),
   Ok(Err(err))=>json!({"ok":false,"error":err}).to_string(),
   Err(_)=>json!({"ok":false,"error":"Внутренняя ошибка Rust. Проверьте сохранение и запустите повтор."}).to_string(),
 }
}
