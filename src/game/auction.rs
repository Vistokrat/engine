use super::*;

// The ladder reserves steps for the optional no-kitty branch. They are never
// compared by trick count alone, since a misère has no numerical target.
pub(crate) fn contract(step: u8) -> (i32, u8) {
    match step {
        MISERE | DARK_MISERE => (0, NT),
        0..=14 => (6 + i32::from(step / 5), step % 5),
        16..=20 => (9, step - 16),
        NINE_NO_KITTY..=26 => (9, step - NINE_NO_KITTY),
        _ => (10, step - TEN),
    }
}

// Manual entries use the digital auction's ladder, including the misère
// steps. The secretary also accepts a bare level and compact suit symbols.
pub(crate) fn manual_rank(label: &str) -> Option<u8> {
    let text = label.to_lowercase().replace(['\u{fe0f}', '\u{fe0e}'], "");
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = text.as_str();
    let text = text.strip_suffix(" втёмную").unwrap_or(text).trim_end();
    let (text, no_kitty) = text
        .strip_suffix(" без прикупа")
        .or_else(|| text.strip_suffix(" without talon"))
        .or_else(|| text.strip_suffix(" without the talon"))
        .map_or((text, false), |label| (label.trim_end(), true));
    if matches!(text, "мизер" | "misère" | "misere") {
        return Some(if no_kitty { DARK_MISERE } else { MISERE });
    }
    let start = text
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(text.len());
    let level = text[..start].parse::<i32>().ok()?;
    let suit = match text[start..].trim_start() {
        "" | "пики" | "♠" | "spades" => 0,
        "трефы" | "♣" | "clubs" => 1,
        "бубны" | "♦" | "diamonds" => 2,
        "червы" | "♥" | "hearts" => 3,
        "бк" | "nt" | "no trump" | "no-trump" => NT,
        _ => return None,
    };
    (0..=31).find(|&step| {
        without_kitty(step) == no_kitty
            && contract(step) == (level, suit)
            && level != 0
    })
}

pub(crate) fn without_kitty(step: u8) -> bool {
    (DARK_MISERE..TEN).contains(&step)
}

pub(crate) fn label(step: u8) -> String {
    let (level, suit) = contract(step);
    let name = if level == 0 {
        "Мизер".to_string()
    } else {
        format!("{level} {}", SUITS[suit as usize])
    };
    if without_kitty(step) {
        format!("{name} без прикупа")
    } else {
        name
    }
}

fn premium(cards: &[Card]) -> i32 {
    let a = cards[0];
    let b = cards[1];
    let x = a % 8;
    let y = b % 8;
    crate::score::tariff::premium(
        i64::from(x.min(y)), i64::from(x.max(y)), a / 8 == b / 8,
    ) as i32
}

impl Game {
    fn opening_level(&self) -> i32 {
        let steps = &self.c.rules.starts;
        let level = steps[self.c.stage.min(steps.len() - 1)];
        level.max(6 + i32::from(self.bombs))
    }

    fn eligible_bid(&self, step: u8) -> bool {
        let (level, _) = contract(step);
        if self.bid.is_some_and(|b| b >= step) {
            return false;
        }
        let dark = self.dark(self.turn);
        if self.bid == Some(MISERE) && self.bidder.is_some_and(|s| self.dark(s)) {
            return if dark {
                level == 9 && step < DARK_MISERE
            } else {
                level == 10
            };
        }
        if step == MISERE {
            return !self.bid_once.contains(&self.turn) && self.opening_level() <= 8;
        }
        if step == DARK_MISERE {
            return self.c.rules.no_kitty_misere
                && self.bid.is_some_and(|b| (16..=20).contains(&b))
                && self.misere_bidder == Some(self.turn);
        }
        if (NINE_NO_KITTY..TEN).contains(&step) {
            return self.c.rules.no_kitty_misere && self.bid.is_some_and(|b| b >= DARK_MISERE);
        }
        level >= self.opening_level()
    }

    fn compulsory(&self) -> bool {
        self.row.level == 6
            && ((self.c.rules.stalingrad && self.row.suit == 0) || self.row.multiplier > 1)
    }

    fn eligible_reject(&self) -> bool {
        let r = &self.c.rules;
        r.reject_kitty
            && self.c.n >= 3
            && self.row.kind == "play"
            && (!matches!(r.profile.as_str(), "nk" | "gdansk") || self.c.four_player_terms())
    }

    fn eligible_bonus(&self) -> bool {
        let r = &self.c.rules;
        r.kitty_bonus
            && self.row.kind == "play"
            && self.c.n >= 3
            && match r.profile.as_str() {
                "nk" => self.c.n == 3,
                "gdansk" => self.c.four_player_terms(),
                _ => true,
            }
    }

    pub(super) fn auction_choices(&self) -> Vec<Choice> {
        use Phase::*;
        let r = &self.c.rules;
        let mut a = vec![];
        match self.phase {
            Bid => {
                let dark = self.dark(self.turn);
                if dark {
                    a.push(Choice::new("look", "Открыть руку"))
                }
                a.push(Choice::new(
                    "pass",
                    if dark {
                        "Пас втёмную"
                    } else {
                        "Пас"
                    },
                ));
                if self.passed.len() + 1 == self.c.active.len() && self.bid.is_none() {
                    a.push(Choice::new("take", "Взять прикуп без заявки"));
                }
                if let (Some(bid), Some(owner)) = (self.bid, self.bidder) {
                    let senior = self.c.active.iter().position(|&s| s == self.turn)
                        < self.c.active.iter().position(|&s| s == owner);
                    if self.passed.len() + 2 == self.c.active.len()
                        && senior
                        && ((!matches!(bid, MISERE | DARK_MISERE))
                            || !self.bid_once.contains(&self.turn))
                        && !(bid == MISERE && self.dark(owner))
                    {
                        a.push(Choice::new("hold", format!("Здесь · {}", label(bid))));
                    }
                }
                for b in 0..=31 {
                    if self.eligible_bid(b) {
                        a.push(Choice::new(
                            format!("bid:{b}"),
                            if dark {
                                format!("{} втёмную", label(b))
                            } else {
                                label(b)
                            },
                        ));
                    }
                }
            }
            Kitty => {
                a.push(Choice::new("take", "Взять прикуп"));
                if self.eligible_reject() {
                    a.push(Choice::new("reject", "Отказаться от прикупа"))
                }
                if self.row.kind == "play"
                    && self.row.multiplier > 1
                    && self.opening_level() <= 8
                    && (!self.revised_deal || self.row.level != 10)
                {
                    a.push(Choice::new("to_misere", "Мизер в светлую"));
                }
            }
            Invite => {
                a.push(Choice::new("alone", "Играть одному"));
                a.push(Choice::new("invite", "Пригласить сдающего"));
            }
            Share => {
                a.push(Choice::new("join", "Разделить мизер"));
                a.push(Choice::new("decline", "Отказаться"));
            }
            Discard => a.extend(self.hands[self.turn].iter().copied().map(Choice::card)),
            Order => {
                let min = self.bid.expect("winning bid");
                for b in min..=31 {
                    if b == MISERE || ((DARK_MISERE..TEN).contains(&b) && !self.row.no_kitty) {
                        continue;
                    }
                    a.push(Choice::new(format!("order:{b}"), label(b)));
                }
                if r.escape > 0 {
                    a.push(Choice::new("escape", format!("Уйти без {}", r.escape)))
                }
            }
            Whist => {
                a.push(Choice::new("whist", "Вист"));
                if !self.compulsory() {
                    a.push(Choice::new("pass", "Пас"));
                    if self.row.level <= 7
                        && self.row.whist.is_empty()
                        && (self.c.n == 2 || self.next_active(self.turn) == self.row.declarer)
                    {
                        a.push(Choice::new("half", "Полвиста"));
                    }
                }
            }
            Ten => {
                a.push(Choice::new("ten:check", "Проверять"));
                a.push(Choice::new("ten:whist", "Вистовать"));
            }
            Half | Dealer => {
                if self.phase == Dealer && r.book_014 && self.inspected.is_none() {
                    for &seat in &self.c.active {
                        if seat != self.row.declarer {
                            a.push(Choice::new(format!("inspect:{seat}"),format!("Рука №{}",seat+1)));
                        }
                    }
                }
                a.push(Choice::new("return", "Вернуть вист"));
                a.push(Choice::new("pass", "Пас"));
            }
            Style => {
                a.push(Choice::new("open", "В светлую"));
                a.push(Choice::new("closed", "Втёмную"));
                if r.return_half
                    && self.row.level <= 7
                    && !self.row.returned
                    && self.turn == self.next_active(self.row.declarer)
                    && !self.compulsory()
                {
                    a.push(Choice::new("half", "Уйти за полвиста"));
                }
            }
            _ => unreachable!(),
        }
        a
    }

    pub(super) fn do_auction(&mut self, choice: Choice) {
        use Phase::*;
        let id = choice.id.as_str();
        // Keep the bidding record public, but never record a hidden discard.
        if self.phase != Discard && id != "look" && !id.starts_with("inspect:") {
            self.bids.push(Note {
                seat: self.turn,
                label: choice.label,
            });
        }
        match self.phase {
            Bid => self.do_bid(id),
            Kitty => {
                if id == "to_misere" {
                    self.row.multiplier = 1;
                    self.set_contract(MISERE);
                    self.looked.push(self.turn);
                    self.after_win();
                    return;
                }
                if id == "reject" {
                    self.exposed = self.kitty.clone();
                    self.row.kitty = -1;
                    self.phase = Order;
                } else {
                    self.take_kitty();
                }
            }
            Invite => {
                if id == "invite" {
                    self.turn = self.c.dealer;
                    self.phase = Share
                } else {
                    self.to_kitty()
                }
            }
            Share => {
                self.row.shared = id == "join";
                self.turn = self.row.declarer;
                self.to_kitty();
            }
            Discard => {
                let card = choice.card.expect("card choice");
                self.hands[self.turn].retain(|&c| c != card);
                self.discard.push(card);
                if self.discard.len() == 2 {
                    if self.row.kind == "misere" {
                        self.begin_play()
                    } else {
                        self.phase = Order
                    }
                }
            }
            Order => {
                if id == "escape" {
                    self.finish("escape");
                    return;
                }
                let b = id["order:".len()..].parse().expect("verified order");
                self.set_contract(b);
                if self.row.level == 10 && self.c.rules.book_014 && self.c.rules.profile == "gdansk" {
                    self.phase = Ten;
                } else if self.row.level == 10 && !self.c.rules.whist_ten {
                    self.open = self.c.rules.book_014;
                    self.begin_play()
                } else {
                    self.phase = Whist;
                    self.turn = self.next_active(self.row.declarer)
                }
            }
            Ten => {
                if id == "ten:check" {
                    self.open = true;
                    self.begin_play();
                } else {
                    self.phase = Whist;
                    self.turn = self.next_active(self.row.declarer);
                }
            }
            Whist => {
                if id == "half" {
                    self.row.whist = vec![self.turn];
                    if self.c.n == 2 {
                        self.finish("half")
                    } else {
                        self.turn = self.next_active(self.row.declarer);
                        self.phase = Half;
                    }
                    return;
                }
                if id == "whist" {
                    self.row.whist.push(self.turn)
                }
                self.turn = self.next_active(self.turn);
                if self.turn != self.row.declarer {
                    return;
                }
                match self.row.whist.len() {
                    0 if self.c.n >= 4 && self.row.level >= 8 => {
                        self.phase = Dealer;
                        self.turn = self.c.dealer
                    }
                    0 => self.finish("conceded"),
                    1 if self.c.n > 2 && !self.compulsory() => {
                        self.turn = self.row.whist[0];
                        self.phase = Style;
                    }
                    _ => self.begin_play(),
                }
            }
            Half | Dealer => {
                if let Some(seat) = id.strip_prefix("inspect:") {
                    self.inspected = Some(seat.parse().expect("validated seat"));
                    return;
                }
                if id == "return" {
                    self.row.whist = vec![self.turn];
                    self.row.returned = true;
                    if self.phase == Dealer {
                        self.open = true;
                        self.solo = Some(self.turn);
                        self.begin_play();
                    } else {
                        self.phase = Style
                    }
                } else if self.phase == Half && self.c.n >= 4 {
                    self.turn = self.c.dealer;
                    self.phase = Dealer;
                } else if self.row.whist.is_empty() {
                    self.finish("conceded")
                } else {
                    self.finish("half")
                }
            }
            Style => {
                if id == "half" {
                    self.phase = Half;
                    self.turn = self.next_active(self.turn);
                } else {
                    self.open = id == "open";
                    if self.open {
                        self.solo = Some(self.turn)
                    }
                    self.begin_play();
                }
            }
            _ => unreachable!(),
        }
    }

    fn take_kitty(&mut self) {
        self.exposed = self.kitty.clone();
        if self.eligible_bonus() {
            self.row.kitty = premium(&self.kitty)
        }
        self.hands[self.turn].append(&mut self.kitty);
        self.hands[self.turn].sort_unstable();
        self.phase = Phase::Discard;
    }

    fn do_bid(&mut self, id: &str) {
        if id == "look" {
            self.looked.push(self.turn);
            return;
        }
        if id == "pass" {
            if self.dark(self.turn) && self.bid.is_none() {
                self.bombs += 1
            }
            self.passed.push(self.turn);
            if self.passed.len() == self.c.active.len() {
                self.row.kind = "pass".into();
                self.row.multiplier = 1 << self.bombs;
                self.begin_play();
                return;
            }
        } else {
            let b = match id {
                "take" => (0..=31)
                    .find(|&b| self.eligible_bid(b) && b != MISERE)
                    .expect("minimum bid"),
                "hold" => self.bid.expect("previous bid"),
                _ => id["bid:".len()..].parse().expect("verified bid"),
            };
            self.bid = Some(b);
            self.bidder = Some(self.turn);
            if b == MISERE {
                self.misere_bidder = Some(self.turn);
            }
            self.bid_once.push(self.turn);
        }
        if self.passed.len() + 1 == self.c.active.len() {
            if let Some(b) = self.bid {
                self.turn = self.bidder.expect("bidder");
                self.row.declarer = self.turn;
                self.row.multiplier = if self.dark(self.turn) { 2 } else { 1 };
                self.row.no_kitty = (DARK_MISERE..TEN).contains(&b);
                self.set_contract(b);
                self.after_win();
                if id == "take" {
                    self.take_kitty();
                }
                return;
            }
        }
        for _ in 0..self.c.active.len() {
            self.turn = self.next_active(self.turn);
            if !self.passed.contains(&self.turn) {
                break;
            }
        }
    }

    fn set_contract(&mut self, b: u8) {
        self.bid = Some(b);
        (self.row.level, self.row.suit) = contract(b);
        self.row.kind = if self.row.level == 0 {
            "misere"
        } else {
            "play"
        }
        .into();
    }

    fn after_win(&mut self) {
        if self.row.kind == "misere" && self.c.rules.shared_misere && self.c.n >= 4 && (!matches!(self.c.rules.profile.as_str(), "gdansk" | "nk") || self.c.four_player_terms()) {
            self.phase = Phase::Invite;
        } else {
            self.to_kitty()
        }
    }

    fn to_kitty(&mut self) {
        if !self.row.no_kitty {
            self.phase = Phase::Kitty
        } else if self.row.kind == "misere" {
            self.begin_play()
        } else {
            self.phase = Phase::Order
        }
    }
}
