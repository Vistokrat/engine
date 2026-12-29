//! Deterministic information-set rollouts. No session seed, wall clock or
//! serialized Game is available once the public observation has been built.
use super::*;

pub(super) fn cards(bits: u32) -> impl Iterator<Item = Card> {
    let mut left = bits;
    std::iter::from_fn(move || {
        if left == 0 {
            return None;
        }
        let c = left.trailing_zeros() as Card;
        left &= left - 1;
        Some(c)
    })
}

pub(super) fn mask(hand: &[Card]) -> u32 {
    hand.iter().fold(0, |hand, &c| hand | (1 << c))
}

fn suit(s: u8) -> u32 {
    255 << (s * 8)
}

#[derive(Clone, Copy, Default)]
struct Trick {
    lead: Option<u8>,
    top: Option<(usize, Card)>,
    played: usize,
}

impl Trick {
    fn push(&mut self, p: usize, c: Card, trump: Option<u8>) {
        let lead = *self.lead.get_or_insert(c / 8);
        if self.top.is_none_or(|(_, other)| {
            play::strength(c, lead, trump) > play::strength(other, lead, trump)
        }) {
            self.top = Some((p, c));
        }
        self.played += 1;
    }
}

pub(super) struct Model {
    pub(super) me: usize,
    pub(super) hand: u32,
    width: usize,
    opening_leader: usize,
    hands: [u32; 3],
    needed: [usize; 3],
    impossible: [u32; 3],
    unseen: u32,
    current: Trick,
    goal: Goal,
    rounds: usize,
    indicators: bool,
    dealer_competes: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Sample {
    pub(super) hands: [u32; 3],
    pub(super) spare: u32,
}

#[derive(Clone, Copy)]
enum Goal {
    Contract(usize),
    Misere(usize),
    Pass,
}

impl Goal {
    fn avoid(self, player: usize) -> bool {
        matches!(self, Self::Pass) || matches!(self, Self::Misere(d) if player==d)
    }
    fn partner(self, player: usize, winner: usize) -> bool {
        matches!(self, Self::Contract(d) if d!=winner && d!=player)
    }
}

impl Model {
    pub(super) fn observe(game: &Game, v: &Observation<'_>) -> Option<Self> {
        if !matches!(
            v.phase,
            Phase::Play | Phase::Bid | Phase::Order | Phase::Discard
        ) || v.hand.is_empty()
        {
            return None;
        }
        // In hussar the dummy, when present, leads and plays after the second
        // hand. On an all-pass it stays out just like ten undealt cards.
        let dummy = game.c.has_dummy() && !v.all_pass;
        let width = game.c.active.len() + usize::from(dummy);
        let opening_leader = if dummy { 2 } else { 0 };
        let seats = || game.c.active.iter().copied().chain(dummy.then_some(2));
        let seat = |id| seats().position(|s| s == id);
        let me = seat(v.owner)?;
        let declarer = if v.phase == Phase::Bid || v.all_pass {
            me
        } else {
            seat(v.declarer)?
        };
        let hand = mask(v.hand);
        let mut hands = [0; 3];
        hands[me] = hand;
        let mut seen = hand | mask(v.spent);
        let mut impossible = [0; 3];
        let indicators = v.all_pass && game.c.rules.reveal_pass && game.c.n > 2;
        // Reconstruct suit voids from the order of publicly played cards.
        // On an indicator both of the first tricks, and then the third, start
        // with the first hand, irrespective of the preceding winner.
        let mut history = v.spent;
        let mut leader = opening_leader;
        let mut rounds = 0;
        while !history.is_empty() {
            let forced = indicators && rounds < 2;
            let lead = history[0] / 8;
            let played = history.get(usize::from(forced)..usize::from(forced) + width)?;
            let mut trick = Trick {
                lead: Some(lead),
                ..Trick::default()
            };
            for (i, &c) in played.iter().enumerate() {
                let p = (leader + i) % width;
                infer(&mut impossible[p], lead, c, v.trump);
                trick.push(p, c, v.trump);
            }
            leader = if forced { 0 } else { trick.top?.0 };
            history = &history[width + usize::from(forced)..];
            rounds += 1;
        }
        let mut needed = [10_usize.checked_sub(rounds)?; 3];
        if width == 2 {
            // Sample ten unknown cards out of play separately. Only the two
            // remaining spare cards can be used as the hypothetical kitty.
            needed[2] = 10;
        }
        let mut current = Trick {
            lead: v.lead,
            ..Trick::default()
        };
        for p in &game.table {
            seen |= 1 << p.card;
            if let Some(i) = seat(p.seat) {
                needed[i] = needed[i].checked_sub(1)?;
                infer(&mut impossible[i], v.lead?, p.card, v.trump);
                current.push(i, p.card, v.trump);
            } else if game.c.n > 3 {
                // In a larger table the dealer can take an indicator trick.
                current.top = Some((3, p.card));
            }
        }
        needed[me] = 0;
        if v.phase != Phase::Bid && !v.all_pass {
            if me == declarer {
                // Only the declarer saw the two buried cards.
                seen |= mask(&game.discard);
            }
            if game.row.multiplier == 1 && !game.row.no_kitty {
                if game.row.kitty == -1 {
                    // A publicly refused kitty is out of play for every seat.
                    seen |= mask(&game.exposed);
                } else if me != declarer {
                    // Accepted exposed cards are either held by the declarer or buried.
                    for (p, deny) in impossible.iter_mut().enumerate() {
                        if p != declarer {
                            *deny |= mask(&game.exposed);
                        }
                    }
                }
            }
        }
        if game.visible_defense() {
            for (i, s) in seats().enumerate() {
                if i != me && i != declarer {
                    hands[i] = mask(&game.hands[s]);
                    seen |= hands[i];
                    needed[i] = 0;
                    if game.revised_deal {
                        // This hand is already known. Its exclusions cannot
                        // force public kitty cards into the declarer's hand
                        // when they could equally be part of the discard.
                        impossible[i] = 0;
                    }
                }
            }
        }
        let goal = if v.all_pass {
            Goal::Pass
        } else if v.misere {
            Goal::Misere(declarer)
        } else {
            Goal::Contract(declarer)
        };
        Some(Self {
            me,
            hand,
            width,
            opening_leader,
            hands,
            needed,
            impossible,
            unseen: !seen,
            current,
            goal,
            rounds,
            indicators,
            dealer_competes: game.c.n > 3,
        })
    }

    pub(super) fn samples(&self, n: usize) -> impl Iterator<Item = Sample> + '_ {
        let mut rng = self.hand ^ self.unseen.rotate_left(9) ^ 0x9e3779b9;
        (0..n).filter_map(move |_| {
            let mut hands = self.hands;
            let mut pool = self.unseen;
            let first = (self.me + 1) % 3;
            let second = (self.me + 2) % 3;
            let order = if random(&mut rng) % 2 == 0 {
                [first, second]
            } else {
                [second, first]
            };
            // Draw the constrained cards first, preserving enough options for
            // the next player. Any leftover unseen cards form the unseen talon.
            for i in order {
                let other = 3 - self.me - i;
                let available = pool & !self.impossible[i];
                let exclusive = available & self.impossible[other];
                let take = self.needed[i];
                if available.count_ones() < take as u32 {
                    return None;
                }
                let mut selected = 0;
                for _ in 0..take {
                    let priority = exclusive & !selected;
                    let choices = if priority != 0 {
                        priority
                    } else {
                        available & !selected
                    };
                    let count = choices.count_ones();
                    let k = random(&mut rng) % count;
                    selected |= 1 << cards(choices).nth(k as usize)?;
                }
                hands[i] |= selected;
                pool &= !selected;
            }
            Some(Sample { hands, spare: pool })
        })
    }

    /// Score remaining tricks from the perspective of the acting hand.
    pub(super) fn evaluate(&self, sample: Sample, card: Card, trump: Option<u8>) -> i32 {
        let mut sim = sample.hands;
        sim[self.me] &= !(1 << card);
        let mut trick = self.current;
        trick.push(self.me, card, trump);
        let mut next = (self.me + 1) % self.width;
        let mut value = 0;
        for round in self.rounds..10 {
            while trick.played < self.width {
                let c = greedy(sim[next], next, trick, trump, self.goal);
                sim[next] &= !(1 << c);
                trick.push(next, c, trump);
                next = (next + 1) % self.width;
            }
            let who = trick.top.expect("completed trick").0;
            value += match self.goal {
                Goal::Contract(d) => i32::from((who == d) == (self.me == d)),
                Goal::Misere(d) => i32::from((who == d) != (self.me == d)),
                Goal::Pass => -i32::from(who == self.me),
            };
            next = if self.indicators && round < 2 { 0 } else { who };
            trick = Trick::default();
            if self.indicators && round == 0 {
                if let Some(indicator) = cards(sample.spare).next() {
                    trick.lead = Some(indicator / 8);
                    if self.dealer_competes {
                        trick.top = Some((3, indicator));
                    }
                }
            }
        }
        value
    }

    pub(super) fn predict(
        &self,
        sample: Sample,
        kept: u32,
        trump: Option<u8>,
        misere: bool,
    ) -> i32 {
        let mut sim = sample.hands;
        sim[self.me] = kept;
        let goal = if misere {
            Goal::Misere(self.me)
        } else {
            Goal::Contract(self.me)
        };
        let mut next = self.opening_leader;
        let mut won = 0;
        for _ in 0..10 {
            let mut trick = Trick::default();
            for _ in 0..self.width {
                let c = greedy(sim[next], next, trick, trump, goal);
                sim[next] &= !(1 << c);
                trick.push(next, c, trump);
                next = (next + 1) % self.width;
            }
            next = trick.top.expect("completed trick").0;
            won += i32::from(next == self.me);
        }
        won
    }
}

fn infer(deny: &mut u32, lead: u8, card: Card, trump: Option<u8>) {
    if card / 8 != lead {
        *deny |= suit(lead);
        if let Some(t) = trump {
            if card / 8 != t {
                *deny |= suit(t);
            }
        }
    }
}

fn random(state: &mut u32) -> u32 {
    *state = state.wrapping_mul(1664525).wrapping_add(1013904223);
    *state ^ (*state >> 13)
}

fn greedy(hand: u32, p: usize, trick: Trick, trump: Option<u8>, goal: Goal) -> Card {
    let follows = trick.lead.map_or(0, |lead| hand & suit(lead));
    let trumps = trump.map_or(0, |s| hand & suit(s));
    let legal = if follows != 0 {
        follows
    } else if trick.lead.is_some() && trumps != 0 {
        trumps
    } else {
        hand
    };
    let avoid = goal.avoid(p);
    let partner = trick.top.is_some_and(|(winner, _)| goal.partner(p, winner));
    let sacrifice = avoid || matches!(goal, Goal::Misere(_));
    cards(legal)
        .max_by_key(|&c| {
            let rank = i32::from(c % 8);
            let load = rank + if Some(c / 8) == trump { 10 } else { 0 };
            if let Some(lead) = trick.lead {
                let wins = trick.top.is_none_or(|(_, card)| {
                    play::strength(c, lead, trump) > play::strength(card, lead, trump)
                });
                if sacrifice {
                    if wins {
                        -40 - load
                    } else {
                        load
                    }
                } else if partner {
                    if wins {
                        -30 - load
                    } else {
                        -load
                    }
                } else if wins {
                    40 - load
                } else {
                    -load
                }
            } else if sacrifice {
                -rank
            } else {
                let draw = if matches!(goal,Goal::Contract(d) if d==p)
                    && Some(c / 8) == trump
                    && trumps.count_ones() > 1
                {
                    4
                } else {
                    0
                };
                rank + draw
            }
        })
        .expect("balanced sampled hands")
}
