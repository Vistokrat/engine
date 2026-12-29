//! Training never accepts a snapshot, seed or bot decision from the client.
//! The sole open lesson is rebuilt from the checked journal, in process memory.
use super::*;
use crate::game::discard_cards;
use crate::practice_gap::saved_shortfall;
use std::sync::Mutex;

struct Point {
    position: Session,
    original: String,
    detail: Value,
}
struct Study {
    db_path: String,
    game: String,
    branch: String,
    revision: i64,
    points: Vec<Point>,
    start: Session,
    base: i64,
    original: Value,
    playing: Option<Session>,
    cursor: usize,
    difference: Option<Value>,
    step: u32,
}
static ACTIVE: Mutex<Option<Study>> = Mutex::new(None);

fn amount(s: &Session) -> i64 {
    s.ledger.balances(&s.rules)[0]
}
fn outcome(s: &Session, base: i64) -> Check<Value> {
    let v = s.view()?;
    let result = v["history"]
        .as_array()
        .and_then(|h| h.last())
        .ok_or("Нет сыгранной сдачи")?;
    Ok(json!({"row":result["result"],"gain":amount(s)-base}))
}
fn caption(game: &Value, id: &str) -> Check<String> {
    if let Some([a, b]) = discard_cards(id) {
        let first = caption(game, &format!("card:{a}"))?;
        let second = caption(game, &format!("card:{b}"))?;
        return Ok(format!("{first}, {second}"));
    }
    let action = game["actions"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["id"] == id))
        .ok_or("Вариант недоступен в этой позиции")?;
    field(action, "label")
}
fn pair_id(first: &str, second: &str) -> Check<String> {
    let a = first.strip_prefix("card:").ok_or("Недопустимый снос")?;
    let b = second.strip_prefix("card:").ok_or("Недопустимый снос")?;
    Ok(format!("discard:{a}:{b}"))
}
fn same_decision(a: &str, b: &str) -> bool {
    match (discard_cards(a), discard_cards(b)) {
        (Some(pair), Some([x, y])) => pair == [x, y] || pair == [y, x],
        _ => a == b,
    }
}
fn compare_decision(
    points: &[Point],
    game: &Value,
    choice: &str,
    label: &str,
) -> Check<(usize, Option<Value>)> {
    let Some(point) = points.first() else {
        return Ok((1, None));
    };
    let mut consumed = 1;
    let mut before = point.detail["label"].clone();
    let same = match (discard_cards(&point.original), discard_cards(choice)) {
        // One new submission can cover both points of a legacy journal.
        (None, Some(_)) if point.detail["phase"] == "discard" => {
            let second = points.get(1).ok_or("Нет второй карты сноса")?;
            let pair = pair_id(&point.original, &second.original)?;
            before = json!(caption(game, &pair)?);
            consumed = 2;
            same_decision(&pair, choice)
        }
        // A legacy client can also replay a new pair one card at a time.
        (Some([a, b]), None) if choice.starts_with("card:") => {
            if game["hand"].as_array().is_some_and(|hand| hand.len() == 12) {
                consumed = 0;
            }
            choice == format!("card:{a}") || choice == format!("card:{b}")
        }
        _ => same_decision(&point.original, choice),
    };
    let difference =
        (!same).then(|| json!({"stage":point.detail["stage"],"before":before,"after":label}));
    Ok((consumed, difference))
}
fn stage(g: &Value) -> String {
    match g["phase"].as_str().unwrap_or("") {
        "bid" => "Торговля".into(),
        "order" => "Заказ".into(),
        "discard" => "Снос".into(),
        "play" => format!(
            "Взятка {}",
            1 + g["tricks"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_i64)
                .sum::<i64>()
        ),
        _ => g["title"].as_str().unwrap_or("Решение").to_owned(),
    }
}
fn begin(con: &Connection, id: &str, branch: String, rev: i64) -> Check<Value> {
    let (last, current) = load(con, id)?;
    if last.manual
        || last.humans != 1
        || last.game.is_some()
        || current != rev
        || last.view()?["surrendered"] == true
    {
        return Err("Разбор доступен после завершённой сдачи с ботами".into());
    }
    let mut start = None;
    let mut points = vec![];
    checked_history(con, id, |s, cmd, end| {
        if s.deal.checked_add(1) != Some(end.deal) {
            return Ok(());
        }
        let Some(g) = s.game.as_ref() else {
            return Ok(());
        };
        start.get_or_insert_with(|| s.for_practice());
        if g.actor() == 0 && matches!(cmd["op"].as_str(), Some("act" | "timeout")) {
            let game = g.view();
            let (original, auto) = s.human_decision(cmd)?;
            let first = g.bot_action_level(3);
            let (suggested, reason) = if discard_cards(&original).is_some() {
                let mut after_first = g.clone();
                after_first.act(&first)?;
                let pair = pair_id(&first, &after_first.bot_action_level(3))?;
                (pair, g.coach_reason(&first, &first))
            } else {
                let reason = g.coach_reason(&first, &original);
                (first, reason)
            };
            let advice = if !same_decision(&suggested, &original)
                && game["actions"].as_array().is_some_and(|a| a.len() > 1)
            {
                json!({"label":caption(&game,&suggested)?,"reason":reason})
            } else {
                Value::Null
            };
            let detail = json!({"stage":stage(&game),"label":caption(&game,&original)?,"alternative":advice,
                "phase":game["phase"],"auto":auto});
            points.push(Point {
                position: s.for_practice(),
                original,
                detail,
            });
        }
        Ok(())
    })?;
    let start = start.ok_or("В журнале нет начала сдачи")?;
    let base = amount(&start);
    let original = outcome(&last, base)?;
    let answer = json!({"original":original,"deal":start.deal,"points":points.iter().map(|p|&p.detail).collect::<Vec<_>>()});
    *ACTIVE.lock().map_err(|_| "Тренировка недоступна")? = Some(Study {
        db_path: con.path().unwrap_or_default().into(),
        game: id.into(),
        branch,
        revision: rev,
        points,
        start,
        base,
        original,
        playing: None,
        cursor: 0,
        difference: None,
        step: 0,
    });
    Ok(answer)
}
pub(super) fn run_study(con: &mut Connection, v: &Value) -> Check<Value> {
    let id = key(v, "game")?;
    let branch = key(v, "branch")?;
    let rev: i64 = field(v, "rev")?;
    let tx = db(con.transaction())?;
    if v["op"] == "study" {
        return begin(&tx, &id, branch, rev);
    }
    let mut lock = ACTIVE.lock().map_err(|_| "Тренировка недоступна")?;
    let study = lock
        .as_mut()
        .filter(|x| {
            x.branch == branch
                && x.game == id
                && x.revision == rev
                && x.db_path == tx.path().unwrap_or_default()
        })
        .ok_or("Откройте разбор заново")?;
    if v["op"] == "practice_end" {
        *lock = None;
        return Ok(json!({}));
    }
    let current: Option<i64> = db(tx
        .query_row("SELECT rev FROM games WHERE id=?", [&id], |r| r.get(0))
        .optional())?;
    if current != Some(rev) {
        return Err("Партия изменилась. Откройте разбор заново".into());
    }
    if field::<u32>(v, "step")? != study.step {
        return Err("Это решение уже принято".into());
    }
    let (mut cursor, mut diff) = (study.cursor, study.difference.clone());
    let mut next = if v.get("from").is_some() {
        let index: i32 = field(v, "from")?;
        diff = None;
        if index == -1 {
            cursor = 0;
            study.start.clone()
        } else {
            cursor = usize::try_from(index).map_err(|_| "Нет такой позиции")?;
            study
                .points
                .get(cursor)
                .ok_or("Нет такой позиции")?
                .position
                .clone()
        }
    } else {
        let mut s = study.playing.clone().ok_or("Выберите позицию")?;
        let game = s.game.as_ref().ok_or("Сдача завершена")?.view();
        let choice = key_for_move(v)?;
        let label = caption(&game, &choice)?;
        if diff.is_none() {
            let remaining = study.points.get(cursor..).unwrap_or_default();
            let (consumed, difference) = compare_decision(remaining, &game, &choice, &label)?;
            cursor += consumed;
            diff = difference;
        }
        s.change(&json!({"op":"act","id":choice}), 0)?;
        s
    };
    for _ in 0..128 {
        if !next.game.as_ref().is_some_and(|g| g.actor() != 0) {
            break;
        }
        next.change(&json!({"op":"bot"}), 0)?;
    }
    if next.game.as_ref().is_some_and(|g| g.actor() != 0) {
        return Err("Боты не завершили ход".into());
    }
    let mut answer = json!({"state":next.view()?,"difference":diff,"rev":study.step+1});
    if next.game.is_none() {
        let result = outcome(&next, study.base)?;
        let a = &study.original["row"];
        let b = &result["row"];
        if a["kind"] == "play"
            && b["kind"] == "play"
            && a["declarer"] == 0
            && b["declarer"] == 0
            && a["level"] == b["level"]
            && a["suit"] == b["suit"]
            && a["finish"] == "played"
            && b["finish"] == "played"
        {
            let target: i32 = field(a, "level")?;
            let old: Vec<i32> = field(a, "tricks")?;
            let new: Vec<i32> = field(b, "tricks")?;
            answer["saved"] = json!(saved_shortfall(target, old[0], new[0]));
        }
        answer["result"] = result;
    }
    study.step += 1;
    study.cursor = cursor;
    study.difference = diff;
    study.playing = Some(next);
    Ok(answer)
}
fn key_for_move(v: &Value) -> Check<String> {
    let id: String = field(v, "id")?;
    if id.len() > 100 {
        return Err("Неверное действие".into());
    }
    Ok(id)
}

pub(super) fn statistics(con: &Connection, owner: &str) -> Check<Value> {
    let mut rows = Vec::new();
    for item in owned(con, owner)? {
        if item.manual {
            continue;
        }
        let (s, _) = load(con, &item.id)?;
        if s.humans != 1 {
            continue;
        }
        let v = s.view()?;
        for part in v["segments"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(std::iter::once(&v))
        {
            for entry in part["history"].as_array().into_iter().flatten() {
                let r = &entry["result"];
                rows.push(json!({"profile":part["rules"]["profile"],"kind":r["kind"],
                    "mine":r["declarer"]==0,"level":r["level"],"tricks":r["tricks"][0],
                    "whist":r["whist"].as_array().is_some_and(|a|a.contains(&json!(0))),
                    "finish":r["finish"]}));
            }
        }
    }
    Ok(json!({"rows":rows}))
}
