use super::*;
use crate::{model::Rules, score::Ledger};

fn table(n: usize, profile: &str) -> Context {
    Context::arrange(Rules::preset(profile), n, 1, n - 1, 0)
}

fn advance(game: &mut Game, ids: &[&str]) {
    for id in ids {
        game.act(id).unwrap();
    }
}

#[test]
fn levels_use_the_observation_only() {
    let c = table(3, "peter");
    let mut g = Game::new(&c, 31);
    for mode in [Phase::Bid, Phase::Play] {
        assert_eq!(g.phase, mode);
        let mut other = g.clone();
        other.hands.swap(1, 2);
        if mode == Phase::Bid {
            other.kitty.swap(0, 1);
            std::mem::swap(&mut other.kitty[0], &mut other.hands[2][0]);
        }
        assert_eq!(g.view(), other.view());
        assert!(other.valid_deck());
        for level in 0..=3 {
            let id = g.bot_action_level(level);
            assert_eq!(id, other.bot_action_level(level));
            let actual = g.actions().into_iter().find(|a| a.id != id).unwrap().id;
            let reason = g.coach_reason(&id, &actual);
            assert_eq!(reason, other.coach_reason(&id, &actual));
            assert!(!reason.is_empty());
            if mode == Phase::Play {
                assert!(reason.contains("56"));
                assert!(reason.contains(&g.observation().unwrap().get(&actual).unwrap().label));
            }
        }
        if mode == Phase::Bid {
            advance(&mut g, &["bid:0", "pass", "pass", "take"]);
            g.act(&g.bot_action()).unwrap();
            g.act(&g.bot_action()).unwrap();
            advance(&mut g, &["order:2", "whist", "pass", "closed"]);
        }
    }
    let mut defender = g.clone();
    defender.act(&defender.bot_action()).unwrap();
    let mut swapped = defender.clone();
    std::mem::swap(&mut swapped.discard[0], &mut swapped.hands[0][0]);
    assert!(swapped.valid_deck());
    assert_eq!(defender.view(), swapped.view());
    for level in 0..=3 {
        assert_eq!(
            defender.bot_action_level(level),
            swapped.bot_action_level(level)
        );
    }
    assert!(defender
        .coach_reason("card:255", &defender.bot_action())
        .is_empty());
    assert!(defender
        .coach_reason(&defender.bot_action(), "card:255")
        .is_empty());
}

#[test]
fn last_online_seat_ignores_both_human_hands() {
    let c = Context::arrange(Rules::preset("sochi"), 6, 2, 4, 0);
    assert_eq!(c.active, [5, 0, 1]);
    let mut game = Game::new(&c, 31);
    for phase in [Phase::Bid, Phase::Play] {
        assert_eq!(game.actor(), 5);
        assert_eq!(game.phase, phase);
        let mut hidden = game.clone();
        hidden.hands.swap(0, 1);
        if phase == Phase::Bid {
            std::mem::swap(&mut hidden.hands[0][0], &mut hidden.kitty[0]);
        }
        assert!(hidden.valid_deck());
        for level in 0..=3 {
            assert_eq!(game.bot_action_level(level), hidden.bot_action_level(level));
        }
        if phase == Phase::Bid {
            advance(&mut game, &["bid:0", "pass", "pass", "take"]);
            game.act(&game.bot_action()).unwrap();
            game.act(&game.bot_action()).unwrap();
            advance(&mut game, &["order:2", "whist", "pass", "closed"]);
        }
    }
}

#[test]
fn blind_bid_does_not_read_own_cards() {
    let mut c = table(3, "nk");
    c.rules.blind = true;
    let game = Game::new(&c, 9);
    assert!(game.visible_hand().is_empty());
    let other = Game::new(&c, 10);
    for level in 0..=3 {
        assert_eq!(game.bot_action_level(level), "look");
        assert_eq!(game.bot_action_level(level), other.bot_action_level(level));
    }
}

#[test]
fn open_defense_samples_both_retained_and_discarded_public_kitty() {
    let mut g = Game::new(&table(3, "sochi"), 122);
    advance(&mut g, &["pass", "bid:1", "pass", "take"]);
    let out = rollout::mask(&g.exposed);
    g.act(&format!("discard:{}:{}", g.exposed[0], g.exposed[1]))
        .unwrap();
    advance(&mut g, &["order:1", "whist", "pass", "open"]);
    assert!(g.visible_defense());
    assert_eq!(g.turn, 0);
    assert_eq!(g.row.declarer, 1);
    let sample = |g: &Game| {
        let model = rollout::Model::observe(g, &g.observation().unwrap()).unwrap();
        model
            .samples(512)
            .map(|s| (s.hands, s.spare))
            .collect::<Vec<_>>()
    };
    let draws = sample(&g);
    assert_eq!(draws.len(), 512);
    for (hands, spare) in &draws {
        assert_eq!(hands[2], rollout::mask(&g.hands[2]));
        assert_eq!(hands[1].count_ones(), 10);
        assert_eq!(spare.count_ones(), 2);
        assert_eq!(hands[1] & spare, 0);
        assert_eq!((hands[1] | spare) & out, out);
    }
    assert!(draws.iter().any(|(hands, _)| hands[1] & out == out));
    assert!(draws.iter().any(|(_, spare)| spare & out == out));
    let mut other = g.clone();
    std::mem::swap(&mut other.discard[0], &mut other.hands[1][0]);
    assert_eq!(other.view(), g.view());
    assert_eq!(sample(&other), draws);
    g.revised_deal = false;
    let legacy = sample(&g);
    assert_eq!(legacy.len(), 512);
    assert!(legacy.iter().all(|(hands, _)| hands[1] & out == out));
}

#[test]
fn rejected_public_kitty_never_reenters_a_sample() {
    let mut game = Game::new(&table(3, "rostov"), 21);
    advance(
        &mut game,
        &[
            "bid:0", "pass", "pass", "reject", "order:1", "whist", "whist",
        ],
    );
    assert_eq!(game.row.kitty, -1);
    let out = rollout::mask(&game.exposed);
    assert_eq!(out.count_ones(), 2);
    let mut checked = [0; 3];
    while game.phase == Phase::Play {
        let model = rollout::Model::observe(&game, &game.observation().unwrap()).unwrap();
        let samples: Vec<_> = model.samples(56).collect();
        assert_eq!(samples.len(), 56);
        for sample in samples {
            assert!(sample.hands.iter().all(|hand| hand & out == 0));
            assert_eq!(sample.spare, 0);
        }
        checked[game.turn] += 1;
        game.act(&game.bot_action_level(3)).unwrap();
    }
    assert_eq!(checked, [10, 10, 10]);
}

#[test]
fn defender_does_not_know_a_rejected_blind_kitty() {
    let mut c = table(3, "rostov");
    c.rules.blind = true;
    c.humans = 3;
    let mut game = Game::new(&c, 21);
    advance(
        &mut game,
        &[
            "bid:0", "pass", "pass", "reject", "order:1", "whist", "whist",
        ],
    );
    game.act(&game.bot_action()).unwrap();
    assert_eq!(game.turn, 1);
    assert_eq!(game.row.kitty, -1);
    assert_eq!(game.row.multiplier, 2);
    let mut swapped = game.clone();
    std::mem::swap(&mut swapped.kitty[0], &mut swapped.hands[0][0]);
    swapped.exposed = swapped.kitty.clone();
    assert!(swapped.valid_deck());
    assert_eq!(game.view(), swapped.view());
    let draws = |g: &Game| {
        let model = rollout::Model::observe(g, &g.observation().unwrap()).unwrap();
        model
            .samples(56)
            .map(|s| (s.hands, s.spare))
            .collect::<Vec<_>>()
    };
    let samples = draws(&game);
    assert_eq!(samples.len(), 56);
    assert!(samples.iter().all(|(_, spare)| spare.count_ones() == 2));
    assert_eq!(samples, draws(&swapped));
}

#[test]
fn rollouts_respect_voids_counts_observed_cards_and_own_discard() {
    let mut g = Game::new(&table(3, "sochi"), 122);
    advance(&mut g, &["bid:0", "pass", "pass", "take"]);
    g.act(&g.bot_action()).unwrap();
    g.act(&g.bot_action()).unwrap();
    advance(&mut g, &["order:1", "whist", "whist"]);
    let mut off_suit = false;
    while g.phase == Phase::Play {
        let v = g.observation().unwrap();
        let m = rollout::Model::observe(&g, &v).unwrap();
        let samples: Vec<_> = m.samples(8).collect();
        assert_eq!(samples.len(), 8);
        for sample in samples {
            let mut seen = rollout::mask(&g.spent);
            if g.turn == 0 {
                // Known dead cards never enter the unseen pool.
                seen |= rollout::mask(&g.discard);
            }
            for p in &g.table {
                seen |= 1 << p.card;
            }
            for (p, &possible) in sample.hands.iter().enumerate() {
                assert_eq!(possible & seen, 0);
                assert_eq!(possible.count_ones() as usize, g.hands[p].len());
                seen |= possible;
            }
            assert_eq!(seen & sample.spare, 0);
            assert_eq!(seen | sample.spare, u32::MAX);
            if g.turn == 0 {
                assert_eq!(sample.spare, 0);
            }
        }
        let id = g.bot_action_level(2);
        let c = v.get(&id).unwrap().card.unwrap();
        off_suit |= g.lead().is_some_and(|s| s != c / 8);
        g.act(&id).unwrap();
    }
    assert!(off_suit);
    assert_eq!(g.bot_action_level(3), "");
}

#[test]
fn two_hands_keep_ten_unseen_cards_out_of_play() {
    let mut c = table(2, "sochi");
    c.rules.no_dummy = true;
    for mode in ["play", "misere", "pass"] {
        let mut g = Game::new(&c, 73);
        let mut swapped = g.clone();
        std::mem::swap(&mut swapped.undealt[0], &mut swapped.hands[1][0]);
        std::mem::swap(&mut swapped.undealt[1], &mut swapped.kitty[0]);
        assert_eq!(g.view(), swapped.view());
        assert!(swapped.valid_deck());
        let bid = rollout::Model::observe(&g, &g.observation().unwrap()).unwrap();
        for sample in bid.samples(10) {
            assert_eq!(sample.spare.count_ones(), 2);
            assert_eq!(sample.hands[2].count_ones(), 10);
            assert_eq!(sample.hands[2] & sample.spare, 0);
        }
        for level in 0..=3 {
            assert_eq!(g.bot_action_level(level), swapped.bot_action_level(level));
        }
        if mode == "pass" {
            advance(&mut g, &["pass", "pass"]);
        } else {
            let offer = if mode == "misere" { "bid:15" } else { "bid:1" };
            advance(&mut g, &[offer, "pass", "take"]);
            g.act(&g.bot_action_level(2)).unwrap();
            g.act(&g.bot_action_level(3)).unwrap();
            if mode == "play" {
                advance(&mut g, &["order:1", "whist"]);
            }
        }
        let mut hidden = g.clone();
        hidden.undealt.swap(1, 2);
        if mode != "misere" {
            let idx = hidden.hands[1]
                .iter()
                .position(|c| !hidden.exposed.contains(c))
                .unwrap();
            std::mem::swap(&mut hidden.undealt[0], &mut hidden.hands[1][idx]);
        }
        assert!(hidden.valid_deck());
        assert_eq!(g.view(), hidden.view());
        for level in 2..=3 {
            let id = g.bot_action_level(level);
            assert_eq!(id, hidden.bot_action_level(level));
            let actual = g.actions().into_iter().find(|a| a.id != id).unwrap().id;
            let reason = g.coach_reason(&id, &actual);
            assert!(reason.contains("56"));
            assert_eq!(reason, hidden.coach_reason(&id, &actual));
        }
        for round in 0..20 {
            assert_eq!(g.phase, Phase::Play);
            let m = rollout::Model::observe(&g, &g.observation().unwrap()).unwrap();
            let samples: Vec<_> = m.samples(6).collect();
            assert_eq!(samples.len(), 6);
            for sample in samples {
                assert_eq!(sample.hands[2].count_ones(), 10);
                assert_eq!(sample.hands[2] & rollout::mask(&g.exposed), 0);
                for (i, &seat) in c.active.iter().enumerate() {
                    assert_eq!(sample.hands[i].count_ones() as usize, g.hands[seat].len());
                    assert_eq!(sample.hands[i] & sample.hands[2], 0);
                }
            }
            g.act(&g.bot_action_level(2 + round % 2)).unwrap();
        }
        let row = g.result().unwrap();
        assert_eq!(row.kind, mode);
        assert_eq!(row.tricks.iter().sum::<i32>(), 10);
        assert_eq!(g.spent.len(), 20);
    }
}

#[test]
fn two_hand_levels_change_decisions() {
    let mut c = table(2, "sochi");
    c.rules.no_dummy = true;
    let mut decisions: [Vec<String>; 4] = Default::default();
    for seed in 100..116 {
        let mut g = Game::new(&c, seed);
        for (i, history) in decisions.iter_mut().enumerate() {
            history.push(g.bot_action_level(i as u8));
        }
        advance(&mut g, &["bid:1", "pass", "take"]);
        for (i, history) in decisions.iter_mut().enumerate() {
            history.push(g.bot_action_level(i as u8));
        }
        g.act(&g.bot_action()).unwrap();
        g.act(&g.bot_action()).unwrap();
        advance(&mut g, &["order:1", "whist"]);
        for (i, history) in decisions.iter_mut().enumerate() {
            history.push(g.bot_action_level(i as u8));
        }
    }
    for i in 0..4 {
        for j in 0..i {
            assert_ne!(decisions[i], decisions[j]);
        }
    }
}

#[test]
fn legal_terminating_levels_and_legacy_equivalence() {
    for (profile_index, profile) in crate::model::PROFILES.iter().enumerate() {
        for n in 2..=6 {
            let c = table(n, profile);
            let mut g = Game::new(&c, (profile_index * 17 + n) as u64);
            for turn in 0..100 {
                if g.result().is_some() {
                    break;
                }
                let level = ((turn + n) % 4) as u8;
                let id = g.bot_action_level(level);
                assert_eq!(g.bot_action_level(1), g.bot_action());
                assert_eq!(id, g.bot_action_level(level));
                g.act(&id).unwrap();
            }
            Ledger::new(n).record(&c, &g.result().unwrap()).unwrap();
        }
    }
}

// This is an empirical comparison, deliberately not a flaky strength gate.
// Each candidate takes each seat on every deck against the same legacy policy.
#[test]
#[ignore = "release-mode strength and latency report"]
fn matched_deals() {
    let mut duo = table(2, "sochi");
    duo.rules.no_dummy = true;
    for c in [table(3, "sochi"), duo] {
        compare_levels(&c);
    }
}

fn compare_levels(c: &Context) {
    let mut elapsed = Vec::new();
    for level in 0..=3 {
        let mut balance = 0_i64;
        let mut contracts = 0;
        let mut made = 0;
        let mut deals = 0;
        elapsed.clear();
        for seed in 2000..2064 {
            for tested in 0..c.n {
                let mut g = Game::new(c, seed);
                for _ in 0..100 {
                    if g.result().is_some() {
                        break;
                    }
                    let id = if g.actor() == tested {
                        let start = std::time::Instant::now();
                        let id = g.bot_action_level(level);
                        elapsed.push(start.elapsed().as_micros());
                        id
                    } else {
                        g.bot_action()
                    };
                    g.act(&id).unwrap();
                }
                let row = g.result().expect("bounded deal");
                if row.kind == "play" && row.declarer == tested {
                    contracts += 1;
                    if row.tricks[tested] >= row.level
                        || matches!(row.finish.as_str(), "conceded" | "half")
                    {
                        made += 1;
                    }
                }
                let mut ledger = Ledger::new(c.n);
                ledger.record(c, &row).unwrap();
                let balances = ledger.balances(&c.rules);
                assert_eq!(balances.iter().sum::<i64>(), 0);
                balance += balances[tested];
                deals += 1;
            }
        }
        elapsed.sort_unstable();
        println!("seats={} level {level} n={deals}, balance120={balance}, mean_whists={:.3}, contracts={contracts}, made={made}, decisions={}, p50_us={}, p95_us={}, max_us={}",c.n,balance as f64/(120.0*deals as f64),elapsed.len(),elapsed[elapsed.len()/2],elapsed[elapsed.len()*95/100],elapsed.last().unwrap());
    }
}
