use super::*;

/// A non-trump off-suit discard can never win on rank alone.
pub(crate) fn strength(card: Card, lead: u8, trump: Option<u8>) -> u8 {
    if Some(card / 8) == trump {
        16 + card % 8
    } else if card / 8 == lead {
        8 + card % 8
    } else {
        0
    }
}

impl Game {
    pub(super) fn lead(&self) -> Option<u8> {
        self.table.first().map(|p| p.card / 8)
    }

    pub(super) fn trump(&self) -> Option<u8> {
        (self.row.suit < NT).then_some(self.row.suit)
    }

    fn show_indicator(&self) -> bool {
        self.row.kind == "pass" && self.c.rules.reveal_pass && self.c.n > 2
    }

    /// A marker in three-player all-pass supplies the suit only. The dealer's
    /// card at larger tables and the hussar dummy both compete for the trick.
    pub(super) fn contestants(&self) -> &[Played] {
        match self.table.split_first() {
            Some((head, tail)) if self.c.n == 3 && head.seat == self.c.n => tail,
            _ => &self.table,
        }
    }

    fn completed(&self) -> i32 {
        self.row.tricks.iter().sum()
    }

    pub(super) fn begin_play(&mut self) {
        self.phase = Phase::Play;
        if self.c.has_dummy() && self.row.kind != "pass" {
            self.turn = 2;
            self.solo = Some(self.next_active(self.row.declarer));
            self.open = self.row.multiplier == 1;
        } else {
            self.turn = self.c.active[0];
            if self.row.kind == "misere" {
                self.open = self.row.multiplier == 1;
            }
        }
        self.reveal_indicator();
    }

    fn reveal_indicator(&mut self) {
        if self.show_indicator() && !self.kitty.is_empty() {
            self.table.push(Played {
                seat: if self.c.n == 3 {
                    self.c.n
                } else {
                    self.c.dealer
                },
                card: self.kitty.remove(0),
            });
        }
    }

    pub(super) fn in_suit(&self) -> Option<u8> {
        let lead = self.lead()?;
        let has = |s: &u8| self.hands[self.turn].iter().any(|c| c / 8 == *s);
        if has(&lead) {
            Some(lead)
        } else {
            self.trump().filter(has)
        }
    }

    pub(super) fn play_choices(&self) -> Vec<Choice> {
        if self.phase == Phase::Vote {
            return vec![
                Choice::new("agree", "Согласен"),
                Choice::new("cancel", "Продолжить игру"),
            ];
        }
        if self.phase == Phase::Claim {
            let remaining = unassigned::unassigned(&self.proposed);
            let mut options: Vec<_> = self
                .c
                .active
                .iter()
                .map(|&s| {
                    Choice::new(
                        format!("give:{s}"),
                        format!("Месту {} · осталось {}", s + 1, remaining),
                    )
                })
                .collect();
            options.push(Choice::new("cancel", "Отменить"));
            return options;
        }
        let required = self.in_suit();
        let mut options: Vec<_> = self.hands[self.turn]
            .iter()
            .copied()
            .filter(|&c| required.is_none_or(|s| s == c / 8))
            .map(Choice::card)
            .collect();
        if self.c.humans == self.c.n && self.table.is_empty() {
            options.push(Choice::new("claim", "Завершить по согласию"));
        }
        options
    }

    /// Go collected every seat's approval for this revision. Validate the
    /// proposed final totals against the live trick ledger before settling.
    pub(crate) fn agree_online(&mut self, seat: Seat, tricks: Vec<i32>) -> Result<(), String> {
        if seat != self.actor() || !self.actions().iter().any(|a| a.id == "claim") {
            return Err("Только ходящий может предложить итог между взятками".into());
        }
        if tricks.len() != self.c.n
            || tricks.iter().enumerate().any(|(i, &final_count)| {
                let taken = self.row.tricks[i];
                !(taken..=10).contains(&final_count)
                    || (final_count != taken && !self.c.active.contains(&i))
            })
            || crate::scored_tricks::scored_tricks(&tricks) != 10
        {
            return Err("Распределите только оставшиеся взятки между играющими".into());
        }
        self.row.tricks = tricks;
        self.finish("agreed");
        Ok(())
    }

    pub(super) fn do_play(&mut self, choice: Choice) {
        match choice.id.as_str() {
            "claim" => {
                self.proposed = self.row.tricks.clone();
                self.resume = self.turn;
                self.turn = self.actor();
                self.phase = Phase::Claim;
            }
            "cancel" => {
                self.phase = Phase::Play;
                self.turn = self.resume;
                self.proposed.clear();
            }
            "agree" => {
                self.turn += 1;
                if self.turn == self.c.n {
                    self.row.tricks = std::mem::take(&mut self.proposed);
                    self.finish("agreed");
                }
            }
            _ if self.phase == Phase::Claim => {
                let seat: usize = choice.id["give:".len()..].parse().expect("verified seat");
                self.proposed[seat] += 1;
                if unassigned::unassigned(&self.proposed) == 0 {
                    self.turn = 0;
                    self.phase = Phase::Vote;
                }
            }
            _ => self.lay(choice.card.expect("card choice")),
        }
    }

    fn lay(&mut self, card: Card) {
        self.hands[self.turn].retain(|&c| c != card);
        self.table.push(Played {
            seat: self.turn,
            card,
        });
        let dummy = self.c.has_dummy() && self.row.kind != "pass";
        let count = self.c.active.len()
            + usize::from(dummy)
            + usize::from(self.show_indicator() && self.completed() < 2);
        if self.table.len() < count {
            self.turn = if dummy {
                if self.turn == 2 {
                    self.c.active[0]
                } else if self.turn == self.c.active[1] {
                    2
                } else {
                    self.c.active[1]
                }
            } else {
                self.next_active(self.turn)
            };
            return;
        }

        // If nobody has the suit of a non-competing indicator, use the first
        // real card's suit for deciding the winner. The dealer's card competes.
        let mut lead = self.lead().expect("nonempty trick");
        let contestants = self.contestants();
        if !contestants.iter().any(|p| p.card / 8 == lead) {
            lead = contestants[0].card / 8;
        }
        let owner = contestants
            .iter()
            .max_by_key(|p| strength(p.card, lead, self.trump()))
            .expect("at least two players")
            .seat;
        let winner = if dummy && owner == 2 {
            self.next_active(self.row.declarer)
        } else {
            owner
        };
        self.winner = Some(winner);
        self.row.tricks[winner] += 1;
        self.last = std::mem::take(&mut self.table);
        let public_cards = self
            .last
            .iter()
            .map(|p| {
                let source = if p.seat < self.c.n {
                    format!("№{}", p.seat + 1)
                } else if self.c.n == 2 {
                    "Болван".into()
                } else {
                    "Прикуп".into()
                };
                format!("{} {}", source, card_name(p.card))
            })
            .collect::<Vec<_>>()
            .join(", ");
        self.completed_tricks.push(Note {
            seat: winner,
            label: format!("Взятка {} · {}", self.completed(), public_cards),
        });
        self.spent.extend(self.last.iter().map(|p| p.card));
        if self.completed() == 10 {
            self.finish("played");
        } else {
            self.turn = if self.show_indicator() && self.completed() <= 2 {
                self.c.active[0]
            } else {
                owner
            };
            self.reveal_indicator();
        }
    }
}
