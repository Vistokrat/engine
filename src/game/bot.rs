//! Pure decisions: no RNG seed, unopened kitty, private cards of other
//! players or declarer's discard crosses the observation boundary.
use super::*;
mod policy;
mod rollout;
#[cfg(test)]
mod tests;

struct Observation<'a> {
    hand: &'a [Card],
    phase: Phase,
    options: Vec<Choice>,
    table: &'a [Played],
    lead: Option<u8>,
    spent: &'a [Card],
    trump: Option<u8>,
    declarer: Seat,
    owner: Seat,
    misere: bool,
    all_pass: bool,
    required: i32,
    open_support: bool,
    opponent_count: usize,
}

impl Game {
    pub fn bot_action(&self) -> String {
        self.observation()
            .map_or_else(String::new, |view| view.choose().id.clone())
    }

    fn observation(&self) -> Option<Observation<'_>> {
        let options = self.actions();
        if options.is_empty() {
            return None;
        }
        Some(Observation {
            hand: self.visible_hand(),
            phase: self.phase,
            options,
            table: self.contestants(),
            lead: self.lead(),
            spent: &self.spent,
            trump: self.trump(),
            declarer: self.row.declarer,
            owner: self.turn,
            misere: self.row.kind == "misere",
            all_pass: self.row.kind == "pass",
            required: match self.row.level {
                6 => 4,
                7 => 2,
                _ => 1,
            },
            open_support: !self.row.whist.is_empty(),
            opponent_count: self.c.active.len() - 1,
        })
    }

    /// Old log entries keep the original policy, including all tie breaks.
    pub fn bot_action_level(&self, level: u8) -> String {
        if level == 1 || level > 3 {
            return self.bot_action();
        }
        let Some(view) = self.observation() else {
            return String::new();
        };
        let model = if level >= 2 {
            rollout::Model::observe(self, &view)
        } else {
            None
        };
        policy::decide(&view, model.as_ref(), level, self.bid)
            .id
            .clone()
    }

    /// Describe only the current player's information and a legal alternative.
    pub fn coach_reason(&self, suggested: &str, actual: &str) -> String {
        let Some(view) = self.observation() else {
            return String::new();
        };
        let (Some(choice), Some(played)) = (view.get(suggested), view.get(actual)) else {
            return String::new();
        };
        let cue = policy::reason(&view, choice);
        if suggested != actual {
            if let Some(model) = rollout::Model::observe(self, &view) {
                if let Some(comparison) = policy::compare(&view, &model, choice, played, self.bid) {
                    return format!("{cue} {comparison}");
                }
            }
        }
        cue
    }
}

// Confidence is in tenths of a trick. A missing higher card makes each
// successive honour less certain. A long trump suit earns ruffing value.
fn strength_of(hand: &[Card], trump: Option<u8>) -> i32 {
    let mut total = 0;
    for suit in 0..4 {
        let mut length = 0;
        let mut missing = 0;
        for rank in (0..8).rev() {
            if hand.contains(&(suit * 8 + rank)) {
                length += 1;
                total += match missing {
                    0 => 10,
                    1 => 7,
                    2 => 4,
                    3 => 2,
                    _ => 0,
                };
            } else {
                missing += 1
            }
        }
        if trump == Some(suit) {
            total += (length - 2).max(0) * 6
        }
    }
    total
}

fn misere_risk(hand: &[Card]) -> i32 {
    let mut penalty = 0;
    for s in 0..4 {
        let mut missing_low = 0;
        for rank in 0..8 {
            if hand.contains(&(s * 8 + rank)) {
                penalty += missing_low * missing_low
            } else {
                missing_low += 1
            }
        }
    }
    penalty
}

impl Observation<'_> {
    fn get(&self, id: &str) -> Option<&Choice> {
        self.options.iter().find(|c| c.id == id)
    }

    fn choose(&self) -> &Choice {
        use Phase::*;
        let chosen = match self.phase {
            Bid if self.get("look").is_some() => self.get("look"),
            Bid | Order => self.offer(),
            Discard => self.discard(),
            Dealer if self.hand.is_empty() => {
                self.options.iter().find(|a| a.id.starts_with("inspect:"))
            }
            Ten => self.get("ten:check"),
            Whist | Dealer | Half => {
                let need = if self.open_support {
                    (self.required + 1) / 2
                } else {
                    self.required
                };
                let confidence = strength_of(self.hand, self.trump);
                if confidence + 8 >= need * 10 {
                    self.get(if self.phase == Whist {
                        "whist"
                    } else {
                        "return"
                    })
                } else if confidence >= need * 4 && self.get("half").is_some() {
                    self.get("half")
                } else {
                    self.get("pass")
                }
            }
            Style => self.get("open"),
            Share => self.get(if misere_risk(self.hand) <= 20 {
                "join"
            } else {
                "decline"
            }),
            Invite => self.get("alone"),
            Kitty => self.get("take"),
            Play => self.play(),
            _ => None,
        };
        // If a compulsory whist removes pass, the remaining legal action wins.
        chosen.unwrap_or(&self.options[0])
    }

    fn offer(&self) -> Option<&Choice> {
        let bidding = self.phase == Phase::Bid;
        let mut best = None;
        let mut utility = i32::MIN;
        for action in &self.options {
            let Some((_, suffix)) = action.id.split_once(':') else {
                continue;
            };
            let Some(b) = suffix.parse::<u8>().ok() else {
                continue;
            };
            let (level, suit) = auction::contract(b);
            let value = if level == 0 {
                let risk = misere_risk(self.hand);
                if risk > 12 {
                    continue;
                }
                100 - risk
            } else {
                let est = strength_of(self.hand, (suit < NT).then_some(suit));
                // A kitty is worth a modest allowance during the auction only.
                let margin = est - level * 10 + if bidding && b < NINE_NO_KITTY { 10 } else { 0 };
                if bidding && margin < 0 {
                    continue;
                }
                // Bid conservatively, then after discarding order the most
                // valuable contract covered by the final hand.
                if bidding {
                    margin - level * 2
                } else {
                    level * 10 + margin.min(0) * 4
                }
            };
            if value > utility {
                utility = value;
                best = Some(action)
            }
        }
        if bidding {
            best.or_else(|| self.get("pass"))
        } else if utility < 0 && self.get("escape").is_some() {
            self.get("escape")
        } else {
            best
        }
    }

    fn discard(&self) -> Option<&Choice> {
        // Re-evaluate the best pair after the first discard. A lone short suit
        // is valuable to eliminate even when its rank is not the lowest.
        let mut top = i32::MIN;
        let mut choice = None;
        for action in &self.options {
            let a = action.card?;
            for &b in self.hand {
                if (self.hand.len() > 11) == (a == b) {
                    continue;
                }
                let kept: Vec<_> = self
                    .hand
                    .iter()
                    .copied()
                    .filter(|&c| c != a && c != b)
                    .collect();
                let value = if self.misere {
                    -misere_risk(&kept)
                } else {
                    let shape = (0..4).filter(|s| !kept.iter().any(|c| c / 8 == *s)).count() as i32;
                    (0..=NT)
                        .filter(|&s| s >= self.trump.unwrap_or(NT))
                        .map(|s| strength_of(&kept, (s < NT).then_some(s)) + shape * 2)
                        .max()
                        .unwrap_or_default()
                };
                if value > top {
                    top = value;
                    choice = Some(action)
                }
            }
        }
        choice
    }

    fn play(&self) -> Option<&Choice> {
        let lead = self.lead;
        let defender = !self.all_pass && self.owner != self.declarer;
        let avoid = self.all_pass || (self.misere && !defender);
        let winning = self
            .table
            .iter()
            .max_by_key(|p| play::strength(p.card, lead.unwrap_or(p.card / 8), self.trump));
        let partner = defender && winning.is_some_and(|p| p.seat != self.declarer);
        self.options
            .iter()
            .filter(|a| a.card.is_some())
            .max_by_key(|a| {
                let c = a.card.expect("card");
                let rank = i32::from(c % 8);
                let suit = c / 8;
                let load = rank + if self.trump == Some(suit) { 10 } else { 0 };
                let out_above = (c + 1..suit * 8 + 8)
                    .all(|higher| self.spent.contains(&higher) || self.hand.contains(&higher));
                if let Some(first) = lead {
                    let taken = winning
                        .map(|p| play::strength(p.card, first, self.trump))
                        .unwrap_or(0);
                    let wins = play::strength(c, first, self.trump) > taken;
                    if avoid || self.misere || partner {
                        // On misère the defense should leave the lead to the declarer.
                        if wins {
                            -50 - load
                        } else {
                            load
                        }
                    } else if wins {
                        50 - load
                            + if self.table.len() < self.opponent_count && out_above {
                                10
                            } else {
                                0
                            }
                    } else {
                        -load
                    }
                } else if avoid || self.misere {
                    -rank
                } else if out_above {
                    25 - load
                } else {
                    rank
                }
            })
    }
}
