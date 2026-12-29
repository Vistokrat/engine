use crate::{
    game::{auction, Game, MISERE},
    model::{Context, ResultRow, Rules},
    score::Ledger,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub type Check<T> = Result<T, String>;
pub fn field<T: serde::de::DeserializeOwned>(v: &Value, key: &str) -> Check<T> {
    serde_json::from_value(v[key].clone()).map_err(|_| format!("Неверное поле: {key}"))
}
pub(crate) fn convention(v: &Value) -> Check<Rules> {
    let raw = &v["rules"];
    let profile: String = field(raw, "profile")?;
    let mut preset = serde_json::to_value(Rules::preset(&profile)).map_err(|_| "Нет профиля")?;
    if raw.get("book_014").is_none() {
        preset["book_014"] = json!(false);
    }
    for (k, x) in raw.as_object().ok_or("Недопустимый профиль")? {
        if k != "no_dummy" && preset.get(k).is_none() {
            return Err("Неизвестный параметр профиля".into());
        }
        preset[k] = x.clone();
    }
    if profile == "peter" && preset["hard"] == true {
        if raw.get("progress").is_none() {
            preset["progress"] = json!([2, 4, 8]);
        }
        if raw.get("starts").is_none() {
            preset["starts"] = json!([6, 7, 8]);
        }
    }
    let rules: Rules = serde_json::from_value(preset).map_err(|_| "Ошибка в правилах")?;
    rules.validate()?;
    Ok(rules)
}

pub(crate) fn canonical_bid_label(raw: &str) -> Check<String> {
    if raw.trim().is_empty() || raw.chars().count() > 100 || raw.chars().any(char::is_control) {
        return Err("Укажите краткое действие".into());
    }
    let folded = raw.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let reserved = match folded.as_str() {
        "пас" | "pass" => "Пас",
        "пас втёмную" | "пас втемную" | "blind pass" | "pass blind" => "Пас втёмную",
        "здесь" | "hold" => "Здесь",
        "мизер" | "misère" | "misere" => "Мизер",
        _ => {
            if let Some((prefix, level)) = folded.split_once('·') {
                if matches!(prefix.trim(), "здесь" | "hold") {
                    let step = auction::manual_rank(level).ok_or("Укажите краткое действие")?;
                    return Ok(format!("Здесь · {}", auction::label(step)));
                }
            }
            return Ok(raw.trim().into());
        }
    };
    Ok(reserved.into())
}

// Validate the full prefix, including drafts saved by older engines. Free
// notes never reset the highest known bid. Only a finished auction binds the row.
fn validate_auction<'a>(
    context: &Context,
    actions: impl Iterator<Item = &'a Value>,
    row: Option<&ResultRow>,
) -> Check<()> {
    let active = &context.active;
    let mut queue = active.clone();
    let mut spoken = Vec::new();
    let mut high = None;
    let mut owner = None;
    for action in actions.filter(|a| a["type"] == "bid") {
        if queue.is_empty() || (queue.len() == 1 && !spoken.is_empty()) {
            return Err("Торговля уже завершена".into());
        }
        let seat: usize = field(action, "seat")?;
        if seat != queue.remove(0) {
            return Err("Нарушена очередь заявок или правило кабального мизера".into());
        }
        let label = canonical_bid_label(action["label"].as_str().ok_or("Укажите краткое действие")?)?;
        if matches!(label.as_str(), "Пас" | "Пас втёмную") {
            continue;
        }
        let seniority = |s| active.iter().position(|&p| p == s);
        let held = label.strip_prefix("Здесь · ");
        if label == "Здесь" || held.is_some() {
            if queue.len() != 1
                || owner != queue.first().copied()
                || seniority(seat) >= seniority(queue[0])
                || high.is_none_or(|step| auction::contract(step).0 == 0 && spoken.contains(&seat))
                || held.is_some_and(|label| auction::manual_rank(label) != high)
            {
                return Err("Здесь может объявить только старшая рука из двух оставшихся".into());
            }
            owner = Some(seat);
        } else if let Some(step) = auction::manual_rank(&label) {
            if auction::without_kitty(step) && !context.rules.no_kitty_misere {
                return Err("Этот контракт нельзя заказать без прикупа".into());
            }
            if high.is_some_and(|prev| step <= prev) {
                return Err("Заявка должна быть выше предыдущей".into());
            }
            if step == MISERE && spoken.contains(&seat) {
                return Err("Нарушена очередь заявок или правило кабального мизера".into());
            }
            high = Some(step);
            owner = Some(seat);
        } else if label.starts_with(|c: char| c.is_ascii_digit()) {
            return Err("Укажите краткое действие".into());
        }
        spoken.push(seat);
        queue.push(seat);
    }
    let Some(row) = row.filter(|r| r.kind != "redeal") else {
        return Ok(());
    };
    if queue.is_empty() {
        if row.kind != "pass" {
            return Err("Все спасовали. Запишите распасы или исправьте торговлю".into());
        }
    } else if queue.len() == 1 && !spoken.is_empty() {
        if row.kind == "pass" || row.declarer != queue[0] {
            return Err("Итог не совпадает с победителем торговли".into());
        }
        if let Some(step) = high {
            if row.no_kitty != auction::without_kitty(step) {
                return Err("Контракт ниже выигравшей заявки".into());
            }
            let (level, suit) = auction::contract(step);
            if level == 0 {
                if row.kind != "misere" {
                    return Err("Победитель объявил мизер".into());
                }
            } else if row.kind != "play" || (row.level, row.suit) < (level, suit) {
                return Err("Контракт ниже выигравшей заявки".into());
            }
        }
    }
    Ok(())
}

fn validate_actions(c: &Context, actions: &[Value], row: &ResultRow) -> Check<()> {
    let mut counts = vec![0; c.n];
    let mut previous = c.active[0];
    let mut cards = Vec::new();
    let mut taken = 0;
    let pass_kitty = row.kind == "pass" && c.rules.reveal_pass && c.n >= 3;
    let unknown_dummy = c.has_dummy() && row.kind != "pass";
    for a in actions {
        let seat: usize = field(a, "seat")?;
        if seat >= c.n {
            return Err("Неизвестное место в журнале".into());
        }
        if a["type"] == "card" {
            if c.rules.book_014 && a.get("kind").is_some()
                && (a["kind"] != row.kind || (row.kind=="play" && a["suit"] != row.suit)) {
                return Err("Игра или козырь не совпадают с журналом ходов".into());
            }
            if cards.is_empty() && !unknown_dummy && previous != seat {
                return Err("Проверьте, кому принадлежит ход".into());
            }
            cards.push((seat, field::<usize>(a, "card")?));
        }
        if a["type"] == "winner" {
            if !cards.is_empty() {
                if cards.len() != c.active.len() {
                    return Err("Завершите взятку перед записью".into());
                }
                if !unknown_dummy && !(pass_kitty && taken < 2) {
                    let lead = cards[0].1 / 8;
                    let best = cards
                        .iter()
                        .max_by_key(|(_, id)| {
                            if row.kind == "play" && *id / 8 == row.suit as usize {
                                16 + *id % 8
                            } else if *id / 8 == lead {
                                8 + *id % 8
                            } else {
                                0
                            }
                        })
                        .ok_or("Нет карт")?;
                    if best.0 != seat {
                        return Err("Победитель взятки не соответствует открытым картам".into());
                    }
                }
            }
            if !c.active.contains(&seat) && !(pass_kitty && taken < 2 && seat == c.dealer) {
                return Err("Место не участвует в этой взятке".into());
            }
            counts[seat] += 1;
            taken += 1;
            previous = if pass_kitty && taken <= 2 {
                c.active[0]
            } else {
                seat
            };
            cards.clear();
        }
    }
    if !cards.is_empty() {
        return Err("Не указан победитель последней взятки".into());
    }
    if counts
        .iter()
        .zip(&row.tricks)
        .any(|(min, total)| min > total)
    {
        return Err("Взятки противоречат журналу".into());
    }
    Ok(())
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Entry {
    dealer: usize,
    result: ResultRow,
    notes: Vec<String>,
    actions: Vec<Value>,
    penalties: Vec<i64>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Segment {
    rules: Rules,
    ledger: Ledger,
    balances: Vec<i64>,
    history: Vec<Entry>,
}

const GRACE_MS: u32 = 20_000;
const RESERVE_MS: u32 = 300_000;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct TurnClock {
    reserves: Vec<u32>,
    elapsed_ms: u32,
}

impl TurnClock {
    // The host supplies cumulative decision time so replay needs no wall clock.
    fn elapsed(&self, v: &Value, actor: usize) -> Check<(u32, bool)> {
        let ms: u32 = field(v, "elapsed_ms")?;
        let reserve = *self.reserves.get(actor).ok_or("Нет времени для места")?;
        if reserve > RESERVE_MS || ms > GRACE_MS + RESERVE_MS || ms < self.elapsed_ms {
            return Err("Проверьте время хода".into());
        }
        Ok((ms, ms >= GRACE_MS + reserve))
    }

    fn finish(&mut self, actor: usize, ms: u32) {
        self.reserves[actor] = self.reserves[actor].saturating_sub(ms.saturating_sub(GRACE_MS));
        self.elapsed_ms = 0;
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CloseAgreement {
    deals: usize,
    seats: Vec<usize>,
}

impl CloseAgreement {
    // Transport owns consent. Both phones independently bind the record to
    // a completed club deal and the entire (human-only) nearby table.
    pub(crate) fn validate(
        &self,
        rules: &Rules,
        n: usize,
        humans: usize,
        deals: usize,
        deal: u32,
    ) -> Check<()> {
        if !matches!(rules.profile.as_str(), "nk" | "gdansk")
            || humans != n
            || deals == 0
            || self.deals != deals
            || deals.checked_add(1) != Some(deal as usize)
            || self.seats.iter().copied().ne(0..n)
        {
            return Err("Для закрытия пули нужно согласие всех участников после сдачи".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
    // Absent in older journals. Skipping these preserves their exact snapshot bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_v1: Option<Vec<u8>>,
    pub names: Vec<String>,
    pub humans: usize,
    pub manual: bool,
    pub rules: Rules,
    pub dealer: usize,
    pub deal: u32,
    pub closed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    close_agreement: Option<CloseAgreement>,
    // Missing and false must serialize identically for pre-surrender replay digests.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    surrendered: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    allow_peek: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    online: bool,
    pub ledger: Ledger,
    base: Ledger,
    history: Vec<Entry>,
    segments: Vec<Segment>,
    draft: Vec<Value>,
    pub game: Option<Game>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    clock: Option<TurnClock>,
    #[serde(skip)]
    final_trick: Option<Value>,
}

impl Session {
    pub fn create(v: &Value, seed: u64) -> Check<Self> {
        Self::create_inner(v, seed, false)
    }

    pub(crate) fn create_inner(v: &Value, seed: u64, replay: bool) -> Check<Self> {
        let names: Vec<String> = field(v, "names")?;
        let n = names.len();
        let humans = field(v, "humans")?;
        let manual = field(v, "manual")?;
        let allow_peek = match v.get("allow_peek") {
            None => false,
            Some(Value::Bool(value)) => *value,
            _ => return Err("Неверное поле: allow_peek".into()),
        };
        if allow_peek && (manual || humans != 1 || n != 3) {
            return Err("Подглядывать можно только в одиночной игре с ботами".into());
        }
        let timed = match v.get("timed") {
            None => false,
            Some(Value::Bool(timed)) => *timed,
            _ => return Err("Неверное поле: timed".into()),
        };
        if manual && timed {
            return Err("Таймер недоступен при ручной записи".into());
        }
        let online = v["online"] == true;
        if online && (manual || timed || allow_peek) {
            return Err("В онлайн-игре недоступны ручная запись, таймер и подглядывание".into());
        }
        let dealer = field(v, "dealer")?;
        let rules = convention(v)?;
        if !(2..=6).contains(&n)
            || !(1..=n).contains(&humans)
            || (rules.no_dummy && n != 2)
            || dealer >= n
            || (manual && humans != n)
            || (!online && !manual && humans < n && n != 3)
            || names.iter().any(|name| {
                name.trim().is_empty()
                    || name.chars().count() > 24
                    || name.chars().any(char::is_control)
            })
        {
            return Err("Проверьте состав стола, имена и сдающего".into());
        }
        let owner = v.get("owner").map(|_|field::<String>(v,"owner")).transpose()?;
        if owner.as_ref().is_some_and(|id| id.is_empty() || id.len()>64 || !id.bytes().all(|b|b.is_ascii_alphanumeric())) {
            return Err("Неизвестный профиль".into());
        }
        let ai_v1 = v.get("ai_v1").map(|_|field::<Vec<u8>>(v,"ai_v1")).transpose()?;
        if online && humans < n && ai_v1.is_none() {
            return Err("Укажите уровень каждого бота за онлайн-столом".into());
        }
        if ai_v1.as_ref().is_some_and(|levels| manual || humans==n || levels.len()!=n-humans || levels.iter().any(|&v| v>3)) {
            return Err("Проверьте уровни соперников".into());
        }
        let mut s = Self {
            owner,
            ai_v1,
            names,
            humans,
            manual,
            dealer,
            rules,
            deal: 1,
            closed: false,
            close_agreement: None,
            surrendered: false,
            allow_peek,
            online,
            ledger: Ledger::new(n),
            base: Ledger::new(n),
            history: vec![],
            segments: vec![],
            draft: vec![],
            game: None,
            clock: timed.then(|| TurnClock {
                reserves: vec![RESERVE_MS; humans],
                elapsed_ms: 0,
            }),
            final_trick: None,
        };
        if !manual {
            s.start_deal(v, seed, replay);
            s.play_online_bots()?;
        }
        Ok(s)
    }
    fn start_deal(&mut self, command: &Value, seed: u64, replay: bool) {
        let mut game = Game::new(&self.context(), seed);
        game.revised_deal = !replay || command["revised_deal"] == true;
        self.game = Some(game);
    }

    pub(crate) fn can_view_seat(&self, seat: usize) -> bool {
        !self.manual && seat < self.humans && (self.online || self.humans == self.names.len())
    }
    fn context(&self) -> Context {
        Context::arrange(
            self.rules.clone(),
            self.names.len(),
            self.humans,
            self.dealer,
            self.ledger.stage,
        )
    }
    fn add(&mut self, row: ResultRow, actions: Vec<Value>, penalties: Vec<i64>) -> Check<()> {
        let c = self.context();
        if penalties.len() != c.n
            || penalties
                .iter()
                .any(|&v| !(0..=200).contains(&v) || (v != 0 && !self.rules.penalties))
        {
            return Err("Проверьте штрафы и соглашения".into());
        }
        let redeal = row.kind == "redeal";
        let mut notes = if redeal {
            if !self.manual
                || !actions.iter().any(|a| a["type"] == "ruling")
                || row
                    != (ResultRow {
                        kind: "redeal".into(),
                        finish: "void".into(),
                        tricks: vec![0; c.n],
                        multiplier: 1,
                        ..Default::default()
                    })
            {
                return Err(
                    "Для пересдачи запишите решение стола и не указывайте результат".into(),
                );
            }
            vec!["Пересдача по решению стола. Очередь и ступень сохранены".into()]
        } else {
            validate_actions(&c, &actions, &row)?;
            self.ledger.record(&c, &row)?
        };
        for (i, p) in penalties.iter().enumerate() {
            if *p > 0 {
                self.ledger.mountain[i] = crate::score::tariff::add(self.ledger.mountain[i], *p);
                notes.push(format!("Место {} · штраф в гору {} × ½", i + 1, p));
            }
        }
        self.ledger.validate(c.n)?;
        if !redeal {
            self.dealer = c.next_dealer(row.kind == "pass");
        }
        self.history.push(Entry {
            dealer: c.dealer,
            result: row,
            notes,
            actions,
            penalties,
        });
        self.deal += 1;
        self.closed = self.ledger.complete(&self.rules);
        Ok(())
    }
    fn correct(&mut self, index: usize, row: ResultRow, penalties: Vec<i64>) -> Check<()> {
        if !self.manual || index >= self.history.len() || !self.draft.is_empty() {
            return Err("Нельзя изменить эту запись".into());
        }
        let mut old = std::mem::take(&mut self.history);
        self.deal -= old.len() as u32;
        self.ledger = self.base.clone();
        self.dealer = old[0].dealer;
        self.closed = false;
        old[index].result = row;
        old[index].penalties = penalties;
        for (i, e) in old.into_iter().enumerate() {
            if self.closed || e.dealer != self.dealer {
                return Err(format!(
                    "Исправление меняет очередь или завершает пулю до сдачи {}",
                    i + 1
                ));
            }
            self.add(e.result, e.actions, e.penalties)
                .map_err(|err| format!("Сдача {}: {err}", i + 1))?;
        }
        Ok(())
    }
    fn draft_action(&mut self, event: &Value, legacy_bid: bool) -> Check<()> {
        if self.draft.len() >= 256 {
            return Err("Слишком много действий в сдаче".into());
        }
        let seat: usize = field(event, "seat")?;
        let kind: String = field(event, "type")?;
        let c = self.context();
        if seat >= c.n || (!c.active.contains(&seat) && seat != c.dealer) {
            return Err("Место вне текущей сдачи".into());
        }
        match kind.as_str() {
            "card" => {
                let id: usize = field(event, "card")?;
                let completed = self.draft.iter().filter(|a| a["type"] == "winner").count();
                if completed >= 10 {
                    return Err("Уже указаны десять взяток".into());
                }
                if id >= 32 || self.draft.iter().any(|a| a["card"] == id) {
                    return Err("Карта уже сыграна или неизвестна".into());
                }
                if !c.active.contains(&seat)
                    || self
                        .draft
                        .iter()
                        .filter(|a| a["type"] == "card" && a["seat"] == seat)
                        .count()
                        >= 10
                {
                    return Err("У этого места нет карты для хода".into());
                }
                let current: Vec<_> = self
                    .draft
                    .iter()
                    .rev()
                    .take_while(|e| e["type"] != "winner")
                    .filter(|e| e["type"] == "card")
                    .collect();
                if current.len() >= c.active.len() || current.iter().any(|a| a["seat"] == seat) {
                    return Err("Место уже сыграло в этой взятке. Укажите победителя".into());
                }
                if let Some(last) = current.first() {
                    let pos = c
                        .active
                        .iter()
                        .position(|&i| last["seat"] == i)
                        .ok_or("Неверная рука")?;
                    if c.active[(pos + 1) % c.active.len()] != seat {
                        return Err("Ход вне очереди".into());
                    }
                }
                let mut card = json!({"seat":seat,"type":"card","card":id});
                let mut winner = None;
                if event.get("kind").is_some() {
                    let mode: String = field(event, "kind")?;
                    let suit: u8 = field(event, "suit")?;
                    if !matches!(mode.as_str(), "play" | "misere" | "pass")
                        || suit > 4
                        || (mode != "play" && suit != 4)
                    {
                        return Err("Проверьте тип игры и козырь".into());
                    }
                    let indicator = mode == "pass" && c.rules.reveal_pass && c.n > 2;
                    if current.is_empty() && (!c.has_dummy() || mode == "pass") {
                        let lead = self.draft.iter().rev().find(|e| e["type"] == "winner");
                        let first = if completed == 0 || indicator && completed <= 2 {
                            c.active[0]
                        } else {
                            field(lead.ok_or("Нет последней взятки")?, "seat")?
                        };
                        if first != seat {
                            return Err("Ход вне очереди".into());
                        }
                    }
                    if let Some(first) = self
                        .draft
                        .iter()
                        .find(|e| e["type"] == "card" && e.get("kind").is_some())
                    {
                        if first["kind"] != mode || first["suit"] != suit {
                            return Err("Тип игры или козырь отличается от первого хода".into());
                        }
                    }
                    card["kind"] = json!(mode);
                    card["suit"] = json!(suit);
                    // Unknown dummy and the first two revealed all-pass markers need a human ruling.
                    if current.len() + 1 == c.active.len()
                        && (!c.has_dummy() || mode == "pass")
                        && !(indicator && completed < 2)
                    {
                        let mut cards = Vec::new();
                        for a in current.iter().rev() {
                            cards.push((field::<usize>(a, "seat")?, field::<u8>(a, "card")?));
                        }
                        cards.push((seat, id as u8));
                        let lead = cards[0].1 / 8;
                        winner = cards
                            .iter()
                            .max_by_key(|(_, id)| {
                                crate::game::strength(*id, lead, (suit < 4).then_some(suit))
                            })
                            .map(|x| x.0);
                    }
                }
                self.draft.push(card);
                if let Some(w) = winner {
                    self.draft
                        .push(json!({"seat":w,"type":"winner","auto":true}));
                }
            }
            "winner" => {
                let count = self.draft.iter().filter(|e| e["type"] == "winner").count();
                if count >= 10 {
                    return Err("Уже указаны десять взяток".into());
                }
                let played = self
                    .draft
                    .iter()
                    .rev()
                    .take_while(|e| e["type"] != "winner")
                    .filter(|e| e["type"] == "card")
                    .count();
                if played != 0 && played != c.active.len() {
                    return Err("Завершите взятку перед записью".into());
                }
                self.draft.push(json!({"seat":seat,"type":"winner"}));
            }
            "bid" | "whist" | "kitty" | "order" | "ruling" => {
                let label: String = field(event, "label")?;
                if label.trim().is_empty()
                    || label.chars().count() > 100
                    || label.chars().any(char::is_control)
                {
                    return Err("Укажите краткое действие".into());
                }
                if kind == "bid" && legacy_bid
                    && (!c.active.contains(&seat)
                        || self.draft.iter().any(|a| {
                            a["type"] == "bid" && a["seat"] == seat && a["label"] == "Пас"
                        }))
                {
                    return Err("Игрок уже выбыл из торговли".into());
                }
                if kind == "bid" {
                    if self.draft.iter().any(|a| {
                        matches!(
                            a["type"].as_str(),
                            Some("card" | "winner" | "whist" | "order" | "kitty")
                        )
                    }) {
                        return Err("Торговля уже завершена".into());
                    }
                    if !legacy_bid {
                        let label = canonical_bid_label(&label)?;
                        let bid = json!({"seat":seat,"type":"bid","label":label});
                        validate_auction(&c, self.draft.iter().chain(std::iter::once(&bid)), None)?;
                        self.draft.push(bid);
                        return Ok(());
                    }
                    // Pre-canonical journals used exact text for forfeiture.
                    let bids: Vec<_> = self.draft.iter().filter(|a| a["type"] == "bid").collect();
                    let mut queue = c.active.clone();
                    for bid in bids {
                        if queue.is_empty() {
                            return Err("Торговля завершена".into());
                        }
                        let first = queue.remove(0);
                        if bid["label"] != "Пас" {
                            queue.push(first);
                        }
                    }
                    if queue.first() != Some(&seat)
                        || label == "Мизер"
                            && self
                                .draft
                                .iter()
                                .any(|a| a["type"] == "bid" && a["seat"] == seat)
                    {
                        return Err("Нарушена очередь заявок или правило кабального мизера".into());
                    }
                }
                self.draft
                    .push(json!({"seat":seat,"type":kind,"label":label}));
            }
            _ => return Err("Неизвестный тип действия".into()),
        }
        Ok(())
    }
    fn can_surrender(&self) -> bool {
        !self.closed && !self.online && !self.manual && self.humans == 1
    }

    pub fn change(&mut self, v: &Value, seed: u64) -> Check<()> {
        if self.manual {
            match v["op"].as_str() {
                Some("record") => {
                    validate_auction(
                        &self.context(),
                        self.draft.iter(),
                        Some(&field(v, "row")?),
                    )?;
                }
                Some("correct") => {
                    let index = field::<usize>(v, "index")?;
                    if let Some(entry) = self.history.get(index) {
                        let context = Context::arrange(
                            self.rules.clone(), self.names.len(), self.humans, entry.dealer, 0,
                        );
                        validate_auction(
                            &context,
                            entry.actions.iter(),
                            Some(&field(v, "row")?),
                        )?;
                    }
                }
                _ => {}
            }
        }
        self.apply_change(v, seed, false)?;
        self.play_online_bots()
    }

    // Only the stored journal can select historical timeout and deal behaviour.
    // Its per-event snapshot digests are still checked by service::replay.
    pub(crate) fn replay_change(&mut self, v: &Value, seed: u64) -> Check<()> {
        self.apply_change(v, seed, true)?;
        self.play_online_bots()
    }

    // One external command commits one revision, including the deterministic
    // replies. Replay follows the same path. Never advance to the next deal.
    fn play_online_bots(&mut self) -> Check<()> {
        if !self.online || self.humans == self.names.len() {
            return Ok(());
        }
        let command = json!({"op":"bot"});
        // A broken policy must fail the transaction instead of blocking the room.
        // This is well above a full auction, exchange, defence and ten tricks.
        for _ in 0..256 {
            if self.game.as_ref().is_none_or(|g| g.actor() < self.humans) {
                return Ok(());
            }
            self.apply_change(&command, 0, false)?;
        }
        Err("Боты не завершили ход за онлайн-столом".into())
    }

    fn apply_change(&mut self, v: &Value, seed: u64, replay: bool) -> Check<()> {
        self.final_trick = None;
        let op = v["op"].as_str().ok_or("Нет операции")?;
        if self.surrendered || (self.closed && !matches!(op, "correct" | "switch")) {
            return Err("Пуля закрыта".into());
        }
        match op {
            "online_end" if self.online => {
                // Only completed deals are already in the ledger. A vote never
                // creates a result row for the abandoned deal.
                self.game = None;
                self.closed = true;
            }
            "online_round" if self.online => {
                let mut g = self.game.clone().ok_or("Нет текущей игры")?;
                g.agree_online(field(v, "seat")?, field(v, "tricks")?)?;
                let row = g.result().ok_or("Сдача не завершена")?;
                self.add(row, g.public_record(), vec![0; self.names.len()])?;
                self.game = None;
            }
            "surrender" if self.can_surrender() => {
                self.game = None;
                if let Some(clock) = &mut self.clock {
                    clock.elapsed_ms = 0;
                }
                self.closed = true;
                self.surrendered = true;
            }
            "peek" | "peek_start" | "peek_finish"
                if self.allow_peek && self.humans == 1 && !self.manual =>
            {
                let g = self.game.as_mut().ok_or("Нет текущей игры")?;
                let elapsed = if let Some(clock) = &self.clock {
                    let (ms, expired) = clock.elapsed(v, 0)?;
                    if expired {
                        return Err("Время хода истекло".into());
                    }
                    ms
                } else {
                    0
                };
                match op {
                    "peek_start" => g.start_peek(field(v, "target")?, seed)?,
                    "peek_finish" => g.finish_peek(field(v, "held_ms")?, field(v, "revealed")?)?,
                    _ => g.try_peek(field(v, "target")?, seed)?,
                }
                // This is still the same decision. Debit only on the actual move.
                if let Some(clock) = &mut self.clock {
                    clock.elapsed_ms = elapsed;
                }
            }
            "act" | "bot" | "timeout" | "clock_save" => {
                let g = self.game.as_mut().ok_or("Нет текущей игры")?;
                let actor = g.actor();
                let bot = actor >= self.humans;
                if (op == "bot") != bot {
                    return Err("Сейчас очередь другого игрока".into());
                }
                let (elapsed, expired) = match &mut self.clock {
                    Some(clock) if !bot => {
                        let (ms, expired) = clock.elapsed(v, actor)?;
                        if op == "clock_save" {
                            if expired || ms == clock.elapsed_ms {
                                return Err("Время хода не изменилось или уже истекло".into());
                            }
                            clock.elapsed_ms = ms;
                            return Ok(());
                        }
                        if op == "timeout" && !expired {
                            return Err("Время хода ещё не истекло".into());
                        }
                        (ms, expired)
                    }
                    _ if matches!(op, "clock_save" | "timeout") => {
                        return Err("Таймер не включён".into());
                    }
                    _ => (0, false),
                };
                let id = if bot && self.ai_v1.is_some() {
                    let level = self.ai_v1.as_ref().and_then(|levels|levels.get(actor-self.humans))
                        .ok_or("Не задан уровень бота")?;
                    g.bot_action_level(*level)
                } else if expired && (!replay || v["explicit_consent"] == true) {
                    g.human_timeout()
                } else if bot || expired {
                    g.bot_action()
                } else {
                    field(v, "id")?
                };
                if id.len() > 100 {
                    return Err("Неверное действие".into());
                }
                if self.online && id == "claim" {
                    return Err("Для завершения сдачи начните голосование".into());
                }
                g.act(&id)?;
                if let Some(clock) = self.clock.as_mut().filter(|_| !bot) {
                    clock.finish(actor, elapsed);
                }
                if let Some(row) = g.result() {
                    self.final_trick = g.final_trick();
                    let actions = g.public_record();
                    self.add(row, actions, vec![0; self.names.len()])?;
                    self.game = None;
                }
            }
            "next" if !self.manual && self.game.is_none() => {
                self.start_deal(v, seed, replay)
            }
            "record" if self.manual => {
                let r: ResultRow = field(v, "row")?;
                let penalties = field(v, "penalties")?;
                let draft = std::mem::take(&mut self.draft);
                self.add(r, draft, penalties)?;
            }
            "correct" if self.manual => {
                self.correct(field(v, "index")?, field(v, "row")?, field(v, "penalties")?)?
            }
            "event" if self.manual => {
                self.draft_action(&v["event"], replay && v["canonical_bid"] != true)?
            }
            "undo" if self.manual => {
                let event = self.draft.pop().ok_or("Нет действий для отмены")?;
                if event["auto"] == true {
                    self.draft.pop().ok_or("Нет карты для отмены")?;
                }
            }
            "import" if self.manual && self.history.is_empty() && self.draft.is_empty() => {
                let mut l = Ledger::new(self.names.len());
                l.pool = field(v, "pool")?;
                l.mountain = field(v, "mountain")?;
                l.whists = field(v, "whists")?;
                l.validate(self.names.len())?;
                self.base = l.clone();
                self.ledger = l;
                self.closed = self.ledger.complete(&self.rules);
            }
            "switch" | "close" if self.game.is_none() && self.draft.is_empty() => {
                if op == "close" {
                    if v.get("close_agreement").is_some() {
                        if self.manual || self.online || !self.segments.is_empty() {
                            return Err("Такой стол нельзя закрыть по общему решению".into());
                        }
                        let agreement: CloseAgreement = field(v, "close_agreement")?;
                        agreement.validate(
                            &self.rules,
                            self.names.len(),
                            self.humans,
                            self.history.len(),
                            self.deal,
                        )?;
                        self.close_agreement = Some(agreement);
                    }
                    self.closed = true;
                } else {
                    let rules = convention(v)?;
                    if rules.no_dummy && self.names.len() != 2 {
                        return Err("Игра без болвана доступна только вдвоём".into());
                    }
                    self.segments.push(Segment {
                        rules: self.rules.clone(),
                        ledger: self.ledger.clone(),
                        balances: self.ledger.balances(&self.rules),
                        history: std::mem::take(&mut self.history),
                    });
                    self.rules = rules;
                    self.close_agreement = None;
                    self.base = Ledger::new(self.names.len());
                    self.ledger = self.base.clone();
                    self.closed = false;
                    if !self.manual {
                        self.start_deal(v, seed, replay);
                    }
                }
            }
            _ => return Err("Операция недоступна на этом этапе".into()),
        }
        Ok(())
    }
    pub(crate) fn human_decision(&self, v:&Value) -> Check<(String,bool)> {
        let g=self.game.as_ref().ok_or("Сдача окончена")?;
        if v["op"]=="timeout" || self.clock.as_ref().map(|c|c.elapsed(v,0)).transpose()?.is_some_and(|(_,over)|over) {
            let action = if v["explicit_consent"] == true { g.human_timeout() } else { g.bot_action() };
            Ok((action,true))
        } else { Ok((field(v,"id")?,false)) }
    }

    pub(crate) fn for_practice(&self) -> Self {
        let mut s=self.clone();
        s.clock=None;
        s.allow_peek=false;
        s.final_trick=None;
        s.history.clear();
        s.segments.clear();
        s
    }

    pub fn view(&self) -> Check<Value> {
        let balances = self.ledger.balances(&self.rules);
        self.ledger.audit(&self.rules, &balances)?;
        let mut total = balances.clone();
        for s in &self.segments {
            s.ledger.audit(&s.rules, &s.balances)?;
            if s.balances.len() != total.len() {
                return Err("Состав стола в истории изменился".into());
            }
            for (sum, b) in total.iter_mut().zip(&s.balances) {
                *sum = sum.checked_add(*b).ok_or("Сумма вистов вне диапазона")?;
            }
        }
        if total.iter().copied().map(i128::from).sum::<i128>() != 0 || balances.iter().sum::<i64>() != 0 {
            return Err("Нарушен баланс вистов".into());
        }
        let mut view = json!({"mode":if self.manual{"manual"}else{"digital"},"names":self.names,"humans":self.humans,
      "dealer":self.dealer,"active":self.context().active,"deal":self.deal,"rules":self.rules,"closed":self.closed,
      "surrendered":self.surrendered,"can_surrender":self.can_surrender(),
      "balances":balances,"total":total,"audited":true,"ledger":self.ledger,"segments":self.segments,"history":self.history,
      "draft":self.draft,"game":self.game.as_ref().map(Game::view),"bot":self.game.as_ref().is_some_and(|g|g.actor()>=self.humans)});
        if let Some(levels)=&self.ai_v1 { view["ai_v1"]=json!(levels); }
        if let Some(agreement) = &self.close_agreement {
            view["close_agreement"] = json!(agreement);
        }
        if let Some(clock) = &self.clock {
            view["reserves"] = json!(clock.reserves);
            view["elapsed_ms"] = json!(clock.elapsed_ms);
        }
        if self.humans == 1 {
            if self.allow_peek && !self.manual {
                view["allow_peek"]=json!(true);
                if let Some(status) = self.game.as_ref().and_then(Game::peek_status) {
                    view["peek"] = status;
                }
            }
            if let Some(g) = self.game.as_ref().filter(|g| g.actor() != 0) {
                view["solo_hand"] = g.view_for(0)["hand"].take();
            }
        }
        if let Some(trick) = &self.final_trick {
            view["final_trick"] = trick.clone();
        }
        Ok(view)
    }
}
