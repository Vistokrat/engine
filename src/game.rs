//! A single digital deal. The ledger owns rotation, scoring and the next deal.
//! All seats here are absolute. A dummy hand has index 2 only in a two-seat deal.
use crate::model::{Context, ResultRow};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub(crate) mod auction;
mod bot;
mod peek;
mod play;
mod unassigned;
pub(crate) use play::strength;
#[cfg(test)]
mod tests;

type Seat = usize;
type Card = u8;
const NT: u8 = 4;
pub(crate) const MISERE: u8 = 15;
const DARK_MISERE: u8 = 21; // no kitty, distinct from bidding with an unseen hand
const NINE_NO_KITTY: u8 = 22;
const TEN: u8 = 27;
const SUITS: [&str; 5] = ["пики", "трефы", "бубны", "червы", "БК"];

fn card_name(card: Card) -> String {
    format!(
        "{} {}",
        ["7", "8", "9", "10", "В", "Д", "К", "Т"][(card % 8) as usize],
        SUITS[(card / 8) as usize]
    )
}

pub(crate) fn discard_cards(id: &str) -> Option<[Card; 2]> {
    let (a, b) = id.strip_prefix("discard:")?.split_once(':')?;
    let card = |s: &str| {
        let c = s.parse::<Card>().ok()?;
        (c < 32 && s == c.to_string()).then_some(c)
    };
    let (a, b) = (card(a)?, card(b)?);
    (a != b).then_some([a, b])
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Phase {
    Bid,
    Kitty,
    Discard,
    Order,
    Ten,
    Whist,
    Half,
    Dealer,
    Style,
    Invite,
    Share,
    Play,
    Claim,
    Vote,
    Done,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Played {
    seat: Seat,
    card: Card,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Note {
    seat: Seat,
    label: String,
}

#[derive(Clone, Debug, Serialize)]
struct Choice {
    id: String,
    label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    card: Option<Card>,
}
impl Choice {
    fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            card: None,
        }
    }
    fn card(card: Card) -> Self {
        Self {
            id: format!("card:{card}"),
            label: card_name(card),
            card: Some(card),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Game {
    c: Context,
    // Frozen at deal creation. Omitting false preserves pre-change snapshots.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) revised_deal: bool,
    phase: Phase,
    // At play this is the owner of the moving hand, not necessarily its controller.
    turn: Seat,
    hands: Vec<Vec<Card>>,
    kitty: Vec<Card>,
    // Two-hand house rule: these ten cards never enter a player's hand or view.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    undealt: Vec<Card>,
    exposed: Vec<Card>,
    discard: Vec<Card>,
    spent: Vec<Card>,
    table: Vec<Played>,
    last: Vec<Played>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    completed_tricks: Vec<Note>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    peek: Option<peek::Attempt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    inspected: Option<Seat>,
    winner: Option<Seat>,
    bid: Option<u8>,
    bidder: Option<Seat>,
    passed: Vec<Seat>,
    looked: Vec<Seat>,
    bid_once: Vec<Seat>,
    misere_bidder: Option<Seat>,
    bombs: u8,
    bids: Vec<Note>,
    open: bool,
    solo: Option<Seat>,
    proposed: Vec<i32>,
    resume: Seat,
    row: ResultRow,
}

impl Game {
    pub fn new(c: &Context, seed: u64) -> Self {
        // SplitMix64 drives replayable Fisher-Yates. Rejection removes modulo bias.
        let mut state = seed;
        let mut deck: Vec<_> = (0u8..32).collect();
        for end in (1..deck.len()).rev() {
            let count = end as u64 + 1;
            let index = loop {
                state = state.wrapping_add(0x9e3779b97f4a7c15);
                let mut z = state;
                z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
                z ^= z >> 31;
                if z >= count.wrapping_neg() % count {
                    break (z % count) as usize;
                }
            };
            deck.swap(index, end);
        }
        let mut hands = vec![vec![]; c.n + usize::from(c.has_dummy())];
        for (i, &seat) in c.active.iter().chain(c.has_dummy().then_some(&2)).enumerate() {
            hands[seat] = deck[i * 10..i * 10 + 10].to_vec();
            hands[seat].sort_unstable();
        }
        Self {
            c: c.clone(),
            revised_deal: true,
            phase: Phase::Bid,
            turn: c.active[0],
            hands,
            kitty: deck[30..].to_vec(),
            undealt: if c.n == 2 && c.rules.no_dummy {
                deck[20..30].to_vec()
            } else {
                vec![]
            },
            exposed: vec![],
            discard: vec![],
            spent: vec![],
            table: vec![],
            last: vec![],
            completed_tricks: vec![],
            peek: None,
            inspected: None,
            winner: None,
            bid: None,
            bidder: None,
            passed: vec![],
            looked: vec![],
            bid_once: vec![],
            misere_bidder: None,
            bombs: 0,
            bids: vec![],
            open: false,
            solo: None,
            proposed: vec![],
            resume: 0,
            row: ResultRow {
                tricks: vec![0; c.n],
                multiplier: 1,
                suit: NT,
                ..Default::default()
            },
        }
    }

    pub fn actor(&self) -> Seat {
        if self.phase == Phase::Play {
            if let Some(controller) = self.solo {
                if self.turn != self.row.declarer {
                    return controller;
                }
            }
        }
        self.turn
    }

    pub(crate) fn public_record(&self) -> Vec<Value> {
        if self.phase != Phase::Done {
            return vec![];
        }
        self.bids
            .iter()
            .chain(&self.completed_tricks)
            .map(|entry| json!({"type":"summary","seat":entry.seat,"label":entry.label}))
            .collect()
    }

    pub fn result(&self) -> Option<ResultRow> {
        (self.phase == Phase::Done).then(|| {
            let mut row = self.row.clone();
            row.dark_passers = self
                .earned_bombs()
                .into_iter()
                .filter(|&seat| self.c.n < 4 || seat != self.c.dealer)
                .collect();
            row
        })
    }

    /// Only a completed all-pass earns counters. A waiting seat is never
    /// eligible, even if it has not looked at any cards.
    pub fn earned_bombs(&self) -> Vec<usize> {
        if self.phase != Phase::Done || self.row.kind != "pass" || self.bombs == 0 {
            return vec![];
        }
        self.passed
            .iter()
            .copied()
            .filter(|&seat| self.dark(seat))
            .chain((self.c.n >= 4).then_some(self.c.dealer))
            .collect()
    }

    fn finish(&mut self, how: &str) {
        self.phase = Phase::Done;
        self.row.finish = how.into();
        self.turn = self.c.active[0];
    }

    fn next_active(&self, seat: Seat) -> Seat {
        let i = self
            .c
            .active
            .iter()
            .position(|&s| s == seat)
            .expect("active seat");
        self.c.active[(i + 1) % self.c.active.len()]
    }

    fn dark(&self, seat: Seat) -> bool {
        self.c.rules.blind && !self.looked.contains(&seat)
    }

    pub(crate) fn human_timeout(&self) -> String {
        match self.phase {
            Phase::Claim | Phase::Vote => "cancel".into(),
            _ => self.bot_action(),
        }
    }

    // A blind declarer has already seen their own cards by the order.
    // Keep the bidding flag intact: it also determines the blind bonus.
    fn own_hand_revealed(&self, seat: Seat) -> bool {
        !self.dark(seat)
            || (seat == self.row.declarer
                && self.row.kind != "pass"
                  && !matches!(self.phase, Phase::Bid | Phase::Kitty | Phase::Invite | Phase::Share))
    }

    fn actions(&self) -> Vec<Choice> {
        match self.phase {
            Phase::Done => vec![],
            Phase::Play | Phase::Claim | Phase::Vote => self.play_choices(),
            _ => self.auction_choices(),
        }
    }

    pub fn act(&mut self, id: &str) -> Result<(), String> {
        let invalid = "Недопустимое действие для этой руки или фазы";
        let choices = self.actions();
        let (action, second) = if let Some([a, b]) = discard_cards(id) {
            if self.phase != Phase::Discard || !self.discard.is_empty() || choices.len() != 12 {
                return Err(invalid.into());
            }
            let legal = |card| {
                choices
                    .iter()
                    .find(|c| c.card == Some(card))
                    .cloned()
                    .ok_or(invalid)
            };
            (legal(a)?, Some(legal(b)?))
        } else {
            let action = choices.into_iter().find(|a| a.id == id).ok_or(invalid)?;
            (action, None)
        };
        let mut next = self.clone();
        next.consume_pending();
        match self.phase {
            Phase::Play | Phase::Claim | Phase::Vote => next.do_play(action),
            _ => next.do_auction(action),
        }
        if let Some(card) = second {
            next.do_auction(card);
        }
        if !next.valid_deck() {
            return Err("Нарушена целостность колоды".into());
        }
        *self = next;
        Ok(())
    }

    fn valid_deck(&self) -> bool {
        // exposed and last are historical references, not extra card zones.
        let mut seen = 0_u32;
        for &c in self
            .hands
            .iter()
            .flatten()
            .chain(&self.undealt)
            .chain(&self.kitty)
            .chain(&self.discard)
            .chain(&self.spent)
            .chain(self.table.iter().map(|p| &p.card))
        {
            if c >= 32 || seen & (1 << c) != 0 {
                return false;
            }
            seen |= 1 << c;
        }
        seen == u32::MAX
    }

    fn title(&self) -> String {
        match self.phase {
            Phase::Bid if self.dark(self.turn) => "Торговля втёмную",
            Phase::Bid => "Торговля",
            Phase::Kitty => "Прикуп",
            Phase::Discard => return format!("Снос · осталось {}", 2 - self.discard.len()),
            Phase::Order => "Назначьте контракт",
            Phase::Whist => "Решение защиты",
            Phase::Half => "Вернуть вист?",
            Phase::Ten => "Как играть десятерную?",
            Phase::Dealer if self.c.rules.book_014 && self.inspected.is_none() => "Можно посмотреть одну руку",
            Phase::Dealer => "Вист сдающего",
            Phase::Style => "Как вистовать?",
            Phase::Invite => "Разделить мизер?",
            Phase::Share => "Приглашение на мизер",
            Phase::Play => "Ваш ход",
            Phase::Claim => "Распределите оставшиеся взятки",
            Phase::Vote => {
                return format!(
                    "Принять итог по местам: {}?",
                    self.proposed
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(" · ")
                )
            }
            Phase::Done => "Сдача завершена",
        }
        .into()
    }

    fn visible_hand(&self) -> &[Card] {
        if matches!(self.phase, Phase::Done | Phase::Claim | Phase::Vote)
            || (matches!(self.phase, Phase::Bid | Phase::Kitty | Phase::Invite)
                && self.dark(self.turn))
        {
            &[]
        } else if self.phase == Phase::Share {
            &self.hands[self.row.declarer]
        } else if self.phase == Phase::Dealer {
            if !self.c.rules.book_014 {
                &self.hands[self.next_active(self.row.declarer)]
            } else {
                self.inspected.map_or(&[] as &[Card], |s| self.hands[s].as_slice())
            }
        } else {
            &self.hands[self.turn]
        }
    }

    fn visible_defense(&self) -> bool {
        self.open
            && self.phase == Phase::Play
            && (self.turn != self.row.declarer
                || (self.c.rules.open_lead && self.row.kind != "misere")
                || !self.table.is_empty()
                || self.winner.is_some())
    }

    pub fn view(&self) -> Value {
        self.view_for(self.actor())
    }

    // The tenth trick outlives the table for one response, never a saved game.
    pub(crate) fn final_trick(&self) -> Option<Value> {
        (self.phase == Phase::Done && self.completed_tricks.len() == 10)
            .then(|| json!({"cards":self.last,"winner":self.winner}))
    }

    pub(crate) fn view_for(&self, seat: Seat) -> Value {
        let human = seat == self.actor() && seat < self.c.humans;
        let hand = if human {
            self.visible_hand()
        } else if seat < self.c.humans && self.c.active.contains(&seat)
            && self.own_hand_revealed(seat) && !matches!(self.phase, Phase::Done | Phase::Claim | Phase::Vote)
        {
            self.hands[seat].as_slice()
        } else {
            &[]
        };
        let open: Vec<_> = if self.visible_defense() {
            self.hands
                .iter()
                .enumerate()
                .filter(|(i, h)| *i != self.row.declarer && !h.is_empty())
                .map(|(i, h)| json!({"seat":i,"cards":h}))
                .collect()
        } else {
            vec![]
        };
        let show_kitty = matches!(
            self.phase,
            Phase::Discard
                | Phase::Order
                | Phase::Ten
                | Phase::Whist
                | Phase::Half
                | Phase::Dealer
                | Phase::Style
        ) && (self.row.multiplier == 1
            || (human && self.actor() == self.row.declarer));
        let public_play = self.phase == Phase::Play
            && !self.row.no_kitty
            && self.row.kind != "pass"
            && self.row.multiplier == 1;
        let kitty = if self.phase == Phase::Kitty && self.row.multiplier == 1 {
            self.kitty.as_slice()
        } else if show_kitty || public_play {
            self.exposed.as_slice()
        } else {
            &[]
        };
        let contract = if self.row.kind == "pass" {
            "Распасы".into()
        } else {
            self.bid.map(auction::label).unwrap_or_default()
        };
        json!({
            "phase":self.phase,"title":self.title(),"actor":self.actor(),"playing":self.turn,
            "actions":if human {self.actions()} else {vec![]},
            "hand":hand,"tricks":self.row.tricks,"table":self.table,"last":self.last,"last_winner":self.winner,
            "open":open,"kitty":kitty,
            "trump":self.trump(),"contract":contract,"declarer":self.bidder,"bids":self.bids,
            "whist":self.row.whist,"lead":self.lead(),
            "proposed":self.proposed
        })
    }
}
