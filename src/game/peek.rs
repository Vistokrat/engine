use super::*;

#[cfg(test)]
mod tests;

// Deal-local only. A new Game drops both the attempt and any ban.
// Never include this in Game::view_for, bot observations or shared records.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) enum Attempt {
    Caught,
    Pending {
        trick: usize,
        seat: Seat,
        card: Card,
        watch_ms: u64,
    },
    Used {
        trick: usize,
    },
    Seen {
        trick: usize,
        seat: Seat,
        card: Card,
    },
}

impl Game {
    fn peek_turn(&self) -> bool {
        self.c.humans == 1 && self.c.n == 3 && self.phase == Phase::Play && self.actor() == 0
    }

    fn available(&self) -> bool {
        match self.peek {
            None => true,
            Some(Attempt::Caught | Attempt::Pending { .. }) => false,
            Some(Attempt::Used { trick }) | Some(Attempt::Seen { trick, .. }) => {
                trick != self.completed_tricks.len()
            }
        }
    }

    fn hidden_cards(&self, seat: Seat) -> &[Card] {
        if seat == 0
            || seat == self.turn
            || !self.c.active.contains(&seat)
            || (self.visible_defense() && seat != self.row.declarer)
        {
            return &[];
        }
        // The kitty is historical: what the declarer kept is private.
        // Filtering it would reveal the discard via the target list.
        &self.hands[seat]
    }

    pub(crate) fn start_peek(&mut self, target: Seat, seed: u64) -> Result<(), String> {
        if !self.peek_turn() || !self.available() {
            return Err("Сейчас подглядывать нельзя".into());
        }
        let cards = self.hidden_cards(target);
        if cards.is_empty() {
            return Err("Нет закрытых карт у этого игрока".into());
        }
        let count = cards.len() as u64;
        self.peek = Some(Attempt::Pending {
            trick: self.completed_tricks.len(),
            seat: target,
            card: cards[(seed % count) as usize],
            watch_ms: 1250 + (seed / count) % 1351,
        });
        Ok(())
    }

    pub(crate) fn finish_peek(&mut self, held_ms: u64, revealed: bool) -> Result<(), String> {
        let Some(Attempt::Pending {
            trick,
            seat,
            card,
            watch_ms,
        }) = self.peek
        else {
            return Err("Нет начатой попытки".into());
        };
        if !self.peek_turn() || trick != self.completed_tricks.len() {
            return Err("Попытка уже закончилась".into());
        }
        self.peek = Some(if held_ms >= watch_ms {
            Attempt::Caught
        } else if revealed {
            Attempt::Seen { trick, seat, card }
        } else {
            Attempt::Used { trick }
        });
        Ok(())
    }

    pub(super) fn consume_pending(&mut self) {
        if let Some(Attempt::Pending { trick, .. }) = self.peek {
            self.peek = Some(Attempt::Used { trick });
        }
    }

    // Only for replaying events recorded before 0.1.3.
    pub(crate) fn try_peek(&mut self, target: Seat, seed: u64) -> Result<(), String> {
        if !self.peek_turn() || !self.available() {
            return Err("Сейчас подглядывать нельзя".into());
        }
        let cards = self.hidden_cards(target);
        if cards.is_empty() {
            return Err("Нет закрытых карт у этого игрока".into());
        }
        // Only the engine's recorded event seed is used. Dividing by three
        // before selecting the index decouples card selection from detection.
        self.peek = Some(if seed.is_multiple_of(3) {
            Attempt::Caught
        } else {
            Attempt::Seen {
                trick: self.completed_tricks.len(),
                seat: target,
                card: cards[((seed / 3) % cards.len() as u64) as usize],
            }
        });
        Ok(())
    }

    pub(crate) fn peek_status(&self) -> Option<Value> {
        if !self.peek_turn() {
            return None;
        }
        if self.available() {
            let targets: Vec<_> = self
                .c
                .active
                .iter()
                .copied()
                .filter(|&s| !self.hidden_cards(s).is_empty())
                .collect();
            return (!targets.is_empty()).then(|| json!({"targets":targets}));
        }
        match self.peek {
            Some(Attempt::Pending {
                seat,
                card,
                watch_ms,
                ..
            }) => Some(json!({
                "pending":true, "target":seat, "card":card, "watch_ms":watch_ms
            })),
            Some(Attempt::Used { .. }) => Some(json!({"used":true})),
            Some(Attempt::Caught) => Some(json!({"caught":true})),
            Some(Attempt::Seen { seat, card, .. }) => {
                if self.hidden_cards(seat).contains(&card) {
                    Some(json!({"target":seat,"card":card}))
                } else {
                    Some(json!({"used":true}))
                }
            }
            None => None,
        }
    }
}
