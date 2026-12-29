//! The three columns use half-points. Settlement uses 1/120 of a whist,
//! so division by any legal table size is exact, including five or six.
use crate::math::deficit;
use crate::model::{Context, ResultRow, Rules};
use serde::{Deserialize, Serialize};

pub(crate) mod tariff;

const LIMIT: i64 = 1_000_000_000;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Ledger {
    pub pool: Vec<i64>,
    pub mountain: Vec<i64>,
    pub whists: Vec<Vec<i64>>,
    pub stage: usize,
    pub bombs: Vec<i32>,
}

fn northern(rules: &Rules) -> bool {
    matches!(rules.profile.as_str(), "peter" | "nk" | "gdansk")
}

fn club(rules: &Rules) -> bool {
    matches!(rules.profile.as_str(), "nk" | "gdansk")
}

fn stage_count(rules: &Rules) -> usize {
    let len = rules.progress.len().max(rules.starts.len());
    // Sochi restarts after the third pass deal. A two-price agreement
    // therefore uses its second price twice before returning to the first.
    if rules.profile == "sochi" && len > 1 {
        3
    } else {
        len
    }
}

fn obligation(level: i32) -> i64 {
    tariff::quota(i64::from(level))
}

fn amount(value: i64) -> String {
    let sign = if value < 0 { "−" } else { "" };
    let fraction = if value % 2 == 0 { "" } else { ",5" };
    format!("{sign}{}{fraction}", value.unsigned_abs() / 2)
}

impl Ledger {
    pub fn new(n: usize) -> Self {
        Self {
            pool: vec![0; n],
            mountain: vec![0; n],
            whists: vec![vec![0; n]; n],
            stage: 0,
            bombs: vec![1; n],
        }
    }

    pub fn validate(&self, n: usize) -> Result<(), String> {
        if !(2..=6).contains(&n)
            || self.pool.len() != n
            || self.mountain.len() != n
            || self.whists.len() != n
            || self.bombs.len() != n
            || self.bombs.iter().any(|b| !matches!(b, 1 | 2 | 4 | 8))
            || self.whists.iter().any(|row| row.len() != n)
        {
            return Err("Размеры полей пули не совпадают с составом стола".into());
        }
        if self
            .pool
            .iter()
            .chain(self.whists.iter().flatten())
            .any(|x| !(0..=LIMIT).contains(x))
            || self.mountain.iter().any(|x| !(-LIMIT..=LIMIT).contains(x))
            || self.stage >= 12
        {
            return Err("Значение вне допустимого диапазона записи".into());
        }
        if (0..n).any(|i| self.whists[i][i] != 0) {
            return Err("Нельзя записать висты на себя".into());
        }
        Ok(())
    }

    fn validate_rules(&self, rules: &Rules) -> Result<(), String> {
        rules.validate()?;
        if self.stage >= stage_count(rules) {
            return Err("Ступень распасов не предусмотрена правилами стола".into());
        }
        if rules.no_dummy && self.pool.len() != 2 {
            return Err("Игра без болвана доступна только вдвоём".into());
        }
        if !rules.blind && self.bombs.iter().any(|&v| v != 1) {
            return Err("Бомбы допустимы только при игре втёмную".into());
        }
        Ok(())
    }

    pub fn balances(&self, rules: &Rules) -> Vec<i64> {
        let n = self.pool.len();
        if self.validate(n).is_err() {
            return Vec::new();
        }
        // For NK and Gdańsk this already accounts for adding twice the
        // difference to the mean pool to each mountain, exactly once.
        let north = northern(rules);
        let cost: Vec<i64> = (0..n)
            .map(|i| tariff::cost(north, self.pool[i], self.mountain[i]))
            .collect();
        let total = cost.iter().sum::<i64>();
        (0..n)
            .map(|i| {
                let pairs: i64 = (0..n).map(|j| self.whists[i][j] - self.whists[j][i]).sum();
                tariff::balance(cost[i], total, n as i64, pairs)
            })
            .collect()
    }

    /// Independent double-entry check. Each unordered pair posts equal and
    /// opposite entries, instead of subtracting the mean of the whole table.
    pub fn audit(&self, rules: &Rules, balances: &[i64]) -> Result<(), String> {
        let n = self.pool.len();
        self.validate(n)?;
        self.validate_rules(rules)?;
        let weight = match rules.profile.as_str() {
            "sochi" | "rostov" => 1_i128,
            _ => 2,
        };
        let mut net = vec![0_i128; n];
        for i in 0..n {
            for j in i + 1..n {
                let relative = weight * i128::from(self.pool[i] - self.pool[j])
                    + i128::from(self.mountain[j] - self.mountain[i]);
                let directed = i128::from(self.whists[i][j] - self.whists[j][i]);
                let transfer = relative * 600 / (n as i128) + directed * 60;
                net[i] += transfer;
                net[j] -= transfer;
            }
        }
        if net.into_iter().ne(balances.iter().copied().map(i128::from)) {
            return Err("Итог не совпал с попарной сверкой. Запись отменена".into());
        }
        Ok(())
    }

    pub fn complete(&self, rules: &Rules) -> bool {
        if self.validate(self.pool.len()).is_err() || club(rules) || rules.target <= 0 {
            return false;
        }
        let limit = 2 * i64::from(rules.target);
        if rules.profile == "peter" {
            self.pool.iter().sum::<i64>() >= limit * self.pool.len() as i64
        } else {
            self.pool.iter().all(|value| *value >= limit)
        }
    }

    /// Validate the complete row and its projected postings before switching
    /// ledgers. Rejected edits never advance the all-pass schedule.
    pub fn record(&mut self, c: &Context, r: &ResultRow) -> Result<Vec<String>, String> {
        self.validate(c.n)?;
        self.validate_rules(&c.rules)?;
        check(c, r, self.stage)?;
        let mut next = self.clone();
        let mut book = Book {
            ledger: &mut next,
            c,
            r,
            notes: vec![],
        };
        if r.kind == "pass" {
            book.all_pass();
            if r.multiplier > 1 {
                for seat in r
                    .dark_passers
                    .iter()
                    .copied()
                    .chain((c.n >= 4).then_some(c.dealer))
                {
                    book.ledger.bombs[seat] = tariff::bomb(
                        i64::from(book.ledger.bombs[seat]), i64::from(r.multiplier),
                    ) as i32;
                    book.notes.push(format!(
                        "Место {} · бомба ×{} на следующую игру",
                        seat + 1,
                        book.ledger.bombs[seat]
                    ));
                }
            }
        } else {
            let bonus = book.ledger.bombs[r.declarer];
            if bonus > 1 {
                book.notes.push(format!("Разыграна бомба ×{bonus}"));
            }
            book.contract();
            book.ledger.bombs[r.declarer] = 1;
        }
        let mut notes = book.notes;
        next.validate(c.n)?;
        if next.stage != self.stage {
            notes.push(format!(
                "Ступень распасов {} → {}",
                self.stage + 1,
                next.stage + 1
            ));
        }
        if next.balances(&c.rules).iter().sum::<i64>() != 0 {
            return Err("Ошибка баланса пули".into());
        }
        *self = next;
        Ok(notes)
    }
}

fn check(c: &Context, r: &ResultRow, stage: usize) -> Result<(), String> {
    let p = &c.rules;
    if c.dealer >= c.n
        || c.active.len() != c.n.min(3)
        || c.active
            .iter()
            .enumerate()
            .any(|(i, &seat)| seat != (c.dealer + 1 + i) % c.n)
    {
        return Err("Неверный состав активных мест или сдающий".into());
    }
    if stage != c.stage {
        return Err("Ступень распасов изменилась. Проверьте сдачу".into());
    }
    if !matches!(r.multiplier, 1 | 2 | 4 | 8) || (r.multiplier != 1 && !p.blind) {
        return Err("Множитель не разрешён конвенцией".into());
    }
    if r.kind == "pass" {
        if r.dark_passers.len() > c.active.len()
            || (1_i32 << r.dark_passers.len()) != r.multiplier
            || r.dark_passers
                .iter()
                .enumerate()
                .any(|(i, s)| !c.active.contains(s) || r.dark_passers[..i].contains(s))
        {
            return Err("Отметьте всех пасовавших втёмную".into());
        }
    } else if r.multiplier > 2 || !r.dark_passers.is_empty() {
        return Err("Для контракта допустим только обычный или двойной тариф".into());
    }
    if r.tricks.len() != c.n || r.tricks.iter().any(|v| !(0..=10).contains(v)) {
        return Err("Укажите взятки каждого места от 0 до 10".into());
    }
    let played = matches!(r.finish.as_str(), "played" | "agreed");
    if crate::scored_tricks::scored_tricks(&r.tricks) != if played { 10 } else { 0 } {
        return Err(if played {
            "В завершённой сдаче должно быть 10 взяток"
        } else {
            "При завершении без розыгрыша не указывайте взятки"
        }
        .into());
    }
    for (i, &v) in r.tricks.iter().enumerate() {
        if v == 0 || c.active.contains(&i) {
            continue;
        }
        if !(r.kind == "pass" && i == c.dealer && p.reveal_pass && v <= 2) {
            return Err("Взятки записаны на неиграющее место".into());
        }
    }
    if r.kind == "pass" {
        if !played
            || r.level != 0
            || !r.whist.is_empty()
            || r.shared
            || r.kitty != 0
            || r.returned
            || r.no_kitty
        {
            return Err("В распасах нет контракта, виста и платы за прикуп".into());
        }
        return Ok(());
    }
    let position = c
        .active
        .iter()
        .position(|&s| s == r.declarer)
        .ok_or("Играющий должен быть среди активных мест")?;
    let floor = p.starts[stage.min(p.starts.len() - 1)];
    if r.no_kitty && (!p.no_kitty_misere || (r.kind != "misere" && r.level < 9) || r.kitty != 0) {
        return Err("Этот контракт нельзя заказать без прикупа".into());
    }
    if r.kind == "misere" {
        if floor > 8 {
            return Err(format!("Мизер ниже минимальной заявки {floor}"));
        }
        if !played
            || r.level != 0
            || !r.whist.is_empty()
            || r.returned
            || r.kitty != 0
            || (r.shared && (!p.shared_misere || c.n < 4 || (club(p) && !c.four_player_terms())))
        {
            return Err("Проверьте параметры мизера и право на разделение риска".into());
        }
        return Ok(());
    }
    if r.kind != "play" || !(floor..=10).contains(&r.level) || r.suit > 4 || r.shared {
        return Err(format!("Нужна игра от {floor} до 10 с допустимой мастью"));
    }
    if !(-1..=3).contains(&r.kitty)
        || (r.kitty != 0 && c.n < 3)
        || (r.kitty > 0
            && (!p.kitty_bonus
                || (p.profile == "nk" && c.n != 3)
                || (p.profile == "gdansk" && !c.four_player_terms())))
        || (r.kitty == -1 && (!p.reject_kitty || (club(p) && !c.four_player_terms())))
    {
        return Err("Этот вариант платы за прикуп запрещён".into());
    }
    if r.whist.len() > 2
        || r.whist.iter().enumerate().any(|(k, s)| {
            *s == r.declarer
                || r.whist[..k].contains(s)
                || !(c.active.contains(s) || (*s == c.dealer && r.returned && c.n >= 4))
        })
    {
        return Err("Проверьте состав вистующих".into());
    }
    let first = c.active[(position + 1) % c.active.len()];
    if r.whist.len() == 2 && r.whist[0] != first {
        return Err("Укажите вистующих по очереди, начиная слева от играющего".into());
    }
    if c.n >= 3 && !p.return_half && r.finish == "half" && r.whist.first() == Some(&first) {
        return Err("Первый защитник не может уйти за полвиста по этой конвенции".into());
    }
    if r.returned
        && (r.whist.len() != 1
            || !played
            || c.n == 2
            || (r.level >= 8 && (c.n < 4 || r.whist[0] != c.dealer))
            || (r.level <= 7
                && !p.return_half
                && r.whist[0] != first
                && !(c.n >= 4 && r.whist[0] == c.dealer)))
    {
        return Err("Недопустимый возврат виста".into());
    }
    let forced = r.level == 6 && ((p.stalingrad && r.suit == 0) || r.multiplier > 1);
    if forced && r.finish != "escape" && r.whist.len() != c.active.len() - 1 {
        return Err("На этой шестерной вист обязателен для всей защиты".into());
    }
    let checked = r.level == 10 && if p.book_014 && p.profile == "gdansk" {
        r.whist.is_empty() && matches!(r.finish.as_str(), "played" | "agreed")
    } else { !p.whist_ten };
    match r.finish.as_str() {
        "conceded" if !forced && !checked && r.whist.is_empty() => {}
        "half" if !forced && r.level <= 7 && r.whist.len() == 1 => {}
        "escape" if p.escape != 0 && r.whist.is_empty() => {}
        "played" | "agreed" if checked == r.whist.is_empty() => {}
        _ => return Err("Способ завершения не согласуется с вистами и контрактом".into()),
    }
    Ok(())
}

struct Book<'a> {
    ledger: &'a mut Ledger,
    c: &'a Context,
    r: &'a ResultRow,
    notes: Vec<String>,
}

impl Book<'_> {
    fn mountain(&mut self, i: usize, delta: i64, reason: &str) {
        if delta == 0 {
            return;
        }
        self.ledger.mountain[i] = tariff::add(self.ledger.mountain[i], delta);
        self.notes
            .push(format!("№{} · гора {} ({reason})", i + 1, amount(delta)));
    }

    fn whist(&mut self, i: usize, j: usize, delta: i64, reason: &str) {
        if delta == 0 {
            return;
        }
        self.ledger.whists[i][j] = tariff::add(self.ledger.whists[i][j], delta);
        self.notes.push(format!(
            "№{} → №{} · {} вистов ({reason})",
            i + 1,
            j + 1,
            amount(delta)
        ));
    }

    fn pool(&mut self, i: usize, delta: i64, reason: &str) {
        if delta == 0 {
            return;
        }
        self.ledger.pool[i] = tariff::add(self.ledger.pool[i], delta);
        self.notes
            .push(format!("№{} · пуля {} ({reason})", i + 1, amount(delta)));
    }

    fn award(&mut self, i: usize, credit: i64, deficient: &[usize], reason: &str) {
        if northern(&self.c.rules) {
            self.pool(i, credit, reason);
            return;
        }
        let limit = 2 * i64::from(self.c.rules.target);
        let own = tariff::portion(credit, limit, self.ledger.pool[i]);
        self.pool(i, own, reason);
        let mut remaining = credit - own;
        // Each transfer consumes the entire remainder or closes one more pool.
        while remaining > 0 {
            let mut best = None;
            for step in 1..self.c.n {
                let seat = (i + step) % self.c.n;
                if seat != self.c.dealer && !self.c.active.contains(&seat) {
                    continue;
                }
                let value = self.ledger.pool[seat];
                if value < limit && best.is_none_or(|j: usize| self.ledger.pool[j] < value) {
                    best = Some(seat);
                }
            }
            let Some(seat) = best.filter(|s| !deficient.contains(s)) else {
                self.mountain(i, -remaining, "остаток без помощи");
                break;
            };
            let paid = tariff::portion(remaining, limit, self.ledger.pool[seat]);
            self.pool(seat, paid, "помощь");
            self.whist(i, seat, tariff::help(paid), "помощь");
            remaining -= paid;
        }
    }

    fn all_pass(&mut self) {
        let c = self.c;
        let r = self.r;
        let p = &c.rules;
        let rostov = p.profile == "rostov";
        let mut seats = c.active.clone();
        if c.n >= 4 && p.reveal_pass {
            seats.push(c.dealer);
        }
        let minimum = seats.iter().map(|&s| r.tricks[s]).min().unwrap_or(0);
        let factor = i64::from(r.multiplier);
        let tariff = tariff::pass_rate(
            i64::from(p.progress[c.stage.min(p.progress.len() - 1)]), factor,
        );
        if rostov {
            let winners: Vec<_> = seats
                .iter()
                .copied()
                .filter(|&s| r.tricks[s] == minimum)
                .collect();
            for &loser in &seats {
                if r.tricks[loser] == minimum {
                    continue;
                }
                for &winner in &winners {
                    // This is an exact number of half-whists, even with two winners.
                    let credit = tariff::pass_credit(
                        factor, i64::from(r.tricks[loser]), winners.len() as i64,
                    );
                    self.whist(winner, loser, credit, "ростовские распасы");
                }
            }
        } else {
            for &seat in &seats {
                let loss = tariff::amnesty(tariff, i64::from(r.tricks[seat]), i64::from(minimum));
                self.mountain(seat, loss, "распасы после амнистии");
            }
        }
        if c.n >= 4 && p.dealer_zero && !p.reveal_pass {
            seats.push(c.dealer);
        }
        for &seat in &seats {
            if r.tricks[seat] != 0 || (seat == c.dealer && c.n >= 4 && !p.dealer_zero) {
                continue;
            }
            let reason = "ноль на распасах";
            match p.zero.as_str() {
                "pool" => {
                    let credit = tariff::zero_pool(club(p), rostov, factor, tariff);
                    self.award(seat, credit, &[], reason);
                }
                "mountain" if rostov && self.ledger.mountain[seat] <= 0 => {
                    self.award(seat, tariff::zero_pool(false, true, factor, tariff), &[], reason)
                }
                "mountain" => {
                    let discount = tariff::zero_discount(rostov, northern(p), factor, tariff);
                    self.mountain(seat, -discount, reason);
                }
                _ => {}
            }
        }
        let count = stage_count(p);
        self.ledger.stage = tariff::stage(p.profile == "sochi", c.stage as i64, count as i64) as usize;
    }

    fn kitty(&mut self, rate: i64) {
        let c = self.c;
        let r = self.r;
        let p = &c.rules;
        if r.kitty == 0 {
            return;
        }
        let rejected = r.kitty < 0;
        if rejected && club(p) {
            self.mountain(c.dealer, tariff::refused_club(), "отказ от прикупа");
            return;
        }
        let credit = tariff::kitty(
            rejected, p.profile == "rostov", i64::from(r.kitty), i64::from(r.multiplier), rate,
        );
        let owners = if c.n >= 4 {
            vec![c.dealer]
        } else {
            c.active
                .iter()
                .copied()
                .filter(|&s| s != r.declarer)
                .collect()
        };
        for &s in &owners {
            let part = tariff::share(credit, 1, owners.len() as i64);
            let owner = s as i64;
            let declarer = r.declarer as i64;
            self.whist(
                tariff::sender(rejected, owner, declarer) as usize,
                tariff::sender(!rejected, owner, declarer) as usize,
                part,
                if rejected { "отказ от прикупа" } else { "быстрые взятки" },
            );
        }
    }

    fn contract(&mut self) {
        let c = self.c;
        let r = self.r;
        let p = &c.rules;
        let misere = r.kind == "misere";
        let d = r.declarer;
        let base = tariff::base(misere, i64::from(r.level), i64::from(r.multiplier),
            i64::from(self.ledger.bombs[d]));
        let rate = tariff::rate(northern(p), base);
        let short = tariff::shortfall(
            misere, r.finish == "escape", matches!(r.finish.as_str(), "conceded" | "half"),
            i64::from(r.tricks[d]), i64::from(p.escape), i64::from(deficit(r.level, r.tricks[d])),
        );
        let mut deficient = Vec::new();
        self.kitty(rate);
        if r.finish == "half" {
            self.whist(r.whist[0], d, tariff::share(rate, obligation(r.level), 2), "полвиста");
        } else if !r.whist.is_empty()
            || (p.book_014 && p.profile == "rostov" && r.kind == "play" && r.level == 10
                && matches!(r.finish.as_str(), "played" | "agreed") && short > 0) {
            deficient = self.defense(rate, short);
        }
        let mut participants = vec![d];
        if r.shared {
            participants.push(c.dealer);
        }
        let share = participants.len() as i64;
        for i in participants {
            if short == 0 {
                self.award(
                    i,
                    tariff::share(base, 1, share),
                    &deficient,
                    if misere {
                        "мизер"
                    } else {
                        "сыгранный контракт"
                    },
                );
            } else {
                let reason = if misere {
                    "взятки на мизере"
                } else if r.finish == "escape" {
                    "уход без игры"
                } else {
                    "недобор играющего"
                };
                self.mountain(i, tariff::share(rate, short, share), reason);
            }
        }
        // Validated misère rows have level zero.
        self.ledger.stage = tariff::after_contract(
            club(p), p.profile == "peter", !r.whist.is_empty(), p.exit_on_loss,
            short, i64::from(r.level), self.ledger.stage as i64,
        ) as usize;
    }

    fn defense(&mut self, rate: i64, short: i64) -> Vec<usize> {
        let c = self.c;
        let p = &c.rules;
        let r = self.r;
        let d = r.declarer;
        let total = 10 - i64::from(r.tricks[d]);
        let quota = obligation(r.level);
        let mut deficient = Vec::new();
        let split = short > 0 && p.gentle && r.whist.len() == 1 && !r.returned;
        let partners: Vec<_> = c.active.iter().copied().filter(|s| *s != d).collect();
        if split {
            for &s in &partners {
                self.whist(
                    s,
                    d,
                    tariff::share(rate, total, partners.len() as i64),
                    "джентльменский вист",
                );
            }
        }
        for (position, &s) in r.whist.iter().enumerate() {
            let took = if r.whist.len() == 1 {
                total
            } else {
                i64::from(r.tricks[s])
            };
            if !split {
                self.whist(s, d, tariff::share(rate, took, 1), "взятки защиты");
            }
            if total >= quota {
                continue;
            }
            // Divide the obligation, not the number of tricks already won.
            let loss = tariff::defense_loss(
                r.whist.len() == 1, p.half, p.second_responsible, position as i64, quota, took, rate,
            );
            if loss > 0 {
                deficient.push(s);
                self.mountain(s, loss, "недобор на висте");
            }
        }
        if short > 0 && (p.profile == "rostov" || northern(p)) {
            let bonus = tariff::consolation(
                p.profile == "rostov", i64::from(r.multiplier), rate, short,
            );
            let mut payees = partners;
            if c.n >= 4 {
                payees.push(c.dealer);
            }
            for seat in payees {
                let receiver = tariff::receiver(
                    r.returned, northern(p), p.book_014, c.n as i64, seat as i64, c.dealer as i64,
                    r.whist.first().copied().unwrap_or(seat) as i64,
                ) as usize;
                self.whist(receiver, d, bonus, "консоляция");
            }
        }
        deficient
    }
}

#[cfg(test)]
mod tests;
