use super::*;
use crate::{model::Rules, score::Ledger};

fn context(n: usize, profile: &str) -> Context {
    Context::arrange(Rules::preset(profile), n, n, n - 1, 0)
}

fn path(g: &mut Game, ids: &[&str]) {
    for id in ids {
        g.act(id)
            .unwrap_or_else(|e| panic!("{id}: {e}, {:?}", g.actions()));
    }
}

fn play_out(g: &mut Game) -> ResultRow {
    for _ in 0..100 {
        assert!(g.valid_deck());
        if let Some(row) = g.result() {
            let mut ledger = Ledger::new(g.c.n);
            ledger.stage = g.c.stage;
            ledger
                .record(&g.c, &row)
                .unwrap_or_else(|e| panic!("{e}: {row:?}"));
            return row;
        }
        let action = g.bot_action();
        g.act(&action).unwrap();
    }
    panic!("deal did not terminate: {:?}", g.bids)
}

#[test]
fn closing_frame_contains_only_public_cards_and_winner() {
    let mut game = Game::new(&context(3, "sochi"), 12);
    path(&mut game, &["pass", "pass", "pass"]);
    assert!(game.final_trick().is_none());
    play_out(&mut game);
    let end = game.final_trick().unwrap();
    assert_eq!(end, json!({"winner":game.winner, "cards":game.last}));
    assert_eq!(end["cards"].as_array().unwrap().len(), 3);
}

#[test]
fn remote_seat_sees_own_cards_and_only_its_turn_commands() {
    for n in 2..=6 {
        let c = context(n, "sochi");
        let mut game = Game::new(&c, 731);
        for seat in 0..n {
            let view = game.view_for(seat);
            assert_eq!(view["hand"], json!(game.hands[seat]));
            assert_eq!(view["actions"].as_array().unwrap().is_empty(), seat != game.actor());
            assert_eq!(view["open"], json!([]));
            assert_eq!(view["kitty"], json!([]));
            assert!(view.get("hands").is_none());
            assert!(view.get("discard").is_none());
        }
        let first = game.actor();
        game.act("pass").unwrap();
        assert_eq!(game.view_for(first)["actions"], json!([]));
        assert!(game.view_for(n)["hand"].as_array().unwrap().is_empty());
    }
}

#[test]
fn reproducible_games_rotate_and_score() {
    for profile in crate::model::PROFILES {
        for n in 2..=6 {
            let mut ledger = Ledger::new(n);
            let mut dealer = 0;
            let mut rules = Rules::preset(profile);
            rules.target = 3;
            for seed in 0..300 {
                let c = Context::arrange(rules.clone(), n, n, dealer, ledger.stage);
                let mut g = Game::new(&c, seed);
                let mut copy = g.clone();
                let result = play_out(&mut g);
                assert_eq!(result, play_out(&mut copy));
                assert_eq!(g.view(), copy.view());
                ledger.record(&c, &result).unwrap();
                dealer = c.next_dealer(result.kind == "pass");
                if ledger.complete(&rules) || seed >= 24 && matches!(profile, "nk" | "gdansk") {
                    break;
                }
            }
            assert!(
                ledger.complete(&rules) || matches!(profile, "nk" | "gdansk"),
                "{n} {profile} {ledger:?}"
            );
            assert_eq!(ledger.balances(&rules).iter().sum::<i64>(), 0);
        }
    }
}

#[test]
fn reject_illegal_input_without_mutation() {
    let mut g = Game::new(&context(3, "sochi"), 7);
    path(&mut g, &["bid:0", "pass", "pass", "take"]);
    let id = g.bot_action();
    g.act(&id).unwrap();
    let before = serde_json::to_string(&g).unwrap();
    for illegal in [&*id, "card:32", "order:20", "hold", "pass", "card:007"] {
        assert!(g.act(illegal).is_err());
        assert_eq!(serde_json::to_string(&g).unwrap(), before);
    }
    let id = g.bot_action();
    g.act(&id).unwrap();
    path(&mut g, &["order:0", "whist", "whist"]);
    let lead = g.hands[0]
        .iter()
        .find(|&c| g.hands[1].iter().any(|d| *c / 8 == d / 8))
        .unwrap()
        / 8;
    let card = g.hands[0].iter().find(|&c| c / 8 == lead).unwrap();
    g.act(&format!("card:{card}")).unwrap();
    let off = g.hands[1].iter().find(|&c| c / 8 != lead).unwrap();
    let before = serde_json::to_string(&g).unwrap();
    assert!(g.act(&format!("card:{off}")).is_err());
    assert_eq!(serde_json::to_string(&g).unwrap(), before);
    assert_eq!(play_out(&mut g).tricks.iter().sum::<i32>(), 10);
}

#[test]
fn hidden_hands_do_not_influence_bot_or_visible_state() {
    let mut c = context(3, "peter");
    c.humans = 1;
    let mut g = Game::new(&c, 20);
    let mut changed = g.clone();
    changed.hands.swap(1, 2);
    changed.kitty.reverse();
    assert_eq!(g.view(), changed.view());
    assert_eq!(g.bot_action(), changed.bot_action());
    g.act("pass").unwrap();
    assert!(g.view()["hand"].as_array().unwrap().is_empty());
    assert!(g.view()["actions"].as_array().unwrap().is_empty());
    path(&mut g, &["pass", "pass"]);
    let mut swapped = g.clone();
    swapped.hands.swap(1, 2);
    assert_eq!(g.bot_action(), swapped.bot_action());
    assert_eq!(g.view(), swapped.view());
}

fn discard_pair(g: &mut Game) {
    for _ in 0..2 {
        assert_eq!(g.phase, Phase::Discard);
        let id = g.bot_action();
        g.act(&id).unwrap();
    }
}

#[test]
fn senior_tie_cannot_loop_and_pass_is_final() {
    let mut g = Game::new(&context(3, "peter"), 1);
    path(&mut g, &["bid:0", "bid:1", "pass", "hold"]);
    assert!(g.act("hold").is_err());
    assert!(g.act("bid:15").is_err());
    path(&mut g, &["bid:2", "pass"]);
    assert_eq!(g.actor(), 1);
    path(&mut g, &["take"]);
    discard_pair(&mut g);
    assert!(g.act("order:1").is_err());
    path(&mut g, &["order:2", "pass", "half", "return", "open"]);
    assert!(g.row.returned);
    assert_eq!(g.row.whist, vec![2]);
    assert_eq!(g.actor(), 2);
    play_out(&mut g);
}

#[test]
fn special_contracts_and_blind_play() {
    let mut c = context(3, "nk");
    let mut g = Game::new(&c, 86);
    path(&mut g, &["bid:15", "bid:16", "pass", "bid:21", "pass"]);
    assert_eq!(g.phase, Phase::Play);
    assert!(g.row.no_kitty);
    assert_eq!(g.kitty.len(), 2);
    assert!(g.view()["open"].as_array().unwrap().is_empty());
    let lead = g.bot_action();
    g.act(&lead).unwrap();
    assert_eq!(g.view()["open"].as_array().unwrap().len(), 2);
    assert_eq!(play_out(&mut g).kind, "misere");
    let mut g = Game::new(&c, 86);
    path(
        &mut g,
        &[
            "bid:15", "bid:16", "pass", "bid:21", "bid:22", "pass", "order:22",
        ],
    );
    assert!(play_out(&mut g).no_kitty);
    c.rules.blind = true;
    let mut g = Game::new(&c, 9);
    assert_eq!(g.view()["hand"], json!([]));
    path(&mut g, &["pass", "pass"]);
    assert!(g.act("bid:5").is_err());
    path(&mut g, &["pass"]);
    assert_eq!(play_out(&mut g).multiplier, 8);
    let mut g = Game::new(&c, 80);
    path(&mut g, &["bid:0", "look", "pass", "look", "pass", "take"]);
    discard_pair(&mut g);
    path(&mut g, &["order:0"]);
    assert!(g.act("pass").is_err());
    assert_eq!(g.view()["kitty"], json!([]));
    assert_eq!(play_out(&mut g).multiplier, 2);
}

#[test]
fn hussar_dummy_does_not_vote_or_receive_points() {
    let mut g = Game::new(&context(2, "sochi"), 4);
    path(&mut g, &["bid:1", "pass", "take"]);
    discard_pair(&mut g);
    path(&mut g, &["order:1", "whist"]);
    assert_eq!((g.actor(), g.turn), (1, 2));
    let r = play_out(&mut g);
    assert_eq!(r.tricks.len(), 2);
    assert_eq!(r.tricks.iter().sum::<i32>(), 10);
    let mut g = Game::new(&context(2, "sochi"), 4);
    path(&mut g, &["pass", "pass"]);
    play_out(&mut g);
    assert_eq!(g.hands[2].len(), 10);
    assert_eq!(g.kitty.len(), 2);
}

#[test]
fn blind_declarer_stays_hidden_during_dealer_invitation() {
    let mut c = context(4, "gdansk");
    c.rules.blind = true;
    let mut g = Game::new(&c, 4);
    path(&mut g, &["bid:15", "pass", "pass"]);
    assert_eq!(g.phase, Phase::Invite);
    assert_eq!(g.view_for(0)["hand"], json!([]));
    path(&mut g, &["invite"]);
    assert_eq!(g.phase, Phase::Share);
    assert_eq!(g.view_for(0)["hand"], json!([]));
    assert_eq!(g.view_for(c.dealer)["hand"], json!(g.hands[0]));
    path(&mut g, &["join"]);
    assert_eq!(g.phase, Phase::Kitty);
    assert_eq!(g.view_for(0)["hand"], json!([]));
    path(&mut g, &["take"]);
    assert_eq!(g.view_for(0)["hand"].as_array().unwrap().len(), 12);
}

#[test]
fn dealer_return_and_shared_misere() {
    let mut g = Game::new(&context(4, "gdansk"), 4);
    path(
        &mut g,
        &["bid:15", "pass", "pass", "invite", "join", "take"],
    );
    discard_pair(&mut g);
    assert!(play_out(&mut g).shared);
    let mut g = Game::new(&context(4, "gdansk"), 8);
    path(
        &mut g,
        &[
            "bid:0", "pass", "pass", "reject", "order:1", "pass", "half", "pass", "return",
        ],
    );
    assert_eq!(g.row.whist, vec![3]);
    assert_eq!(g.row.kitty, -1);
    assert!(play_out(&mut g).returned);
}

#[test]
fn claim_requires_every_vote_and_can_be_reversed() {
    let mut g = Game::new(&context(3, "rostov"), 4);
    path(&mut g, &["pass", "pass", "pass"]);
    let before = g.view();
    path(&mut g, &["claim"]);
    for _ in 0..10 {
        path(&mut g, &["give:0"])
    }
    path(&mut g, &["agree", "agree", "cancel"]);
    assert_eq!(g.view(), before);
    path(&mut g, &["claim"]);
    for _ in 0..10 {
        path(&mut g, &["give:2"])
    }
    path(&mut g, &["agree", "agree", "agree"]);
    assert_eq!(play_out(&mut g).tricks, vec![0, 0, 10]);
}

#[test]
fn mandatory_suit_then_trump_then_free_discard() {
    let mut g = Game::new(&context(3, "sochi"), 51);
    let legal = |g: &Game| {
        g.actions()
            .into_iter()
            .map(|choice| choice.id)
            .collect::<Vec<_>>()
    };
    g.phase = Phase::Play;
    g.row.suit = 1;
    g.table = vec![Played { seat: 2, card: 7 }];
    g.hands[0] = vec![0, 1, 8, 24];
    assert_eq!(g.in_suit(), Some(0));
    assert_eq!(legal(&g), ["card:0", "card:1"]);
    g.hands[0] = vec![8, 24];
    assert_eq!(g.in_suit(), Some(1));
    assert_eq!(legal(&g), ["card:8"]);
    g.hands[0] = vec![24];
    assert_eq!(g.in_suit(), None);
    assert_eq!(legal(&g), ["card:24"]);
}

#[test]
fn all_pass_indicator_competes_only_with_separate_dealer() {
    // At three the kitty ace only indicates a suit. At four it actually wins.
    for n in [3, 4, 5, 6] {
        let mut g = Game::new(&context(n, "sochi"), 101);
        let s = 7; // Ace of spades. Seat zero has the seven through king.
        let mut deck = (0..32_u8).filter(|&c| c != s).collect::<Vec<_>>();
        g.kitty = vec![s, deck.pop().unwrap()];
        for i in 0..3 {
            g.hands[i] = deck[i * 10..i * 10 + 10].to_vec();
        }
        path(&mut g, &["pass", "pass", "pass"]);
        assert_eq!(g.lead(), Some(s / 8));
        // The three-seat player leads low. Against the actual dealer ace it
        // can safely shed the king instead.
        assert_eq!(g.bot_action(), if n == 3 { "card:0" } else { "card:6" });
        for _ in 0..3 {
            g.act(&g.bot_action()).unwrap();
        }
        assert_eq!(g.winner, Some(if n > 3 { g.c.dealer } else { 0 }));
        assert_eq!(g.last.len(), 4);
        assert_eq!(g.turn, 0);
        assert_eq!(g.table.len(), 1);
        for _ in 0..3 {
            g.act(&g.bot_action()).unwrap();
        }
        assert_eq!(g.turn, 0);
        assert!(g.table.is_empty());
        play_out(&mut g);
    }
}

#[test]
fn closed_defense_stays_private_and_settled_kitty_bonuses_score() {
    for n in [3, 4] {
        let mut g = Game::new(&context(n, "sochi"), 31);
        path(&mut g, &["pass", "pass", "take"]);
        discard_pair(&mut g);
        path(&mut g, &["order:2", "whist", "pass", "closed"]);
        assert_eq!(g.view()["open"], json!([]));
        let mut alternate = g.clone();
        alternate.hands.swap(1, 2);
        assert_eq!(g.view(), alternate.view());
        assert_eq!(g.bot_action(), alternate.bot_action());
        play_out(&mut g);
    }
}

#[test]
fn compulsory_whists_checked_ten_escape_and_floor() {
    let mut c = context(3, "sochi");
    c.rules.stalingrad = true;
    let mut g = Game::new(&c, 1);
    path(&mut g, &["bid:0", "pass", "pass", "take"]);
    discard_pair(&mut g);
    path(&mut g, &["order:0"]);
    assert!(g.act("pass").is_err());
    path(&mut g, &["whist"]);
    assert!(g.act("half").is_err());
    assert_eq!(play_out(&mut g).whist, vec![1, 2]);
    let mut g = Game::new(&context(3, "rostov"), 4);
    path(&mut g, &["bid:28", "pass", "pass", "take"]);
    discard_pair(&mut g);
    path(&mut g, &["order:31"]);
    assert_eq!(g.phase, Phase::Play);
    assert!(play_out(&mut g).whist.is_empty());
    let mut c = context(3, "nk");
    c.stage = 1;
    let mut g = Game::new(&c, 4);
    assert!(g.act("bid:4").is_err());
    path(&mut g, &["bid:5", "pass", "pass", "take"]);
    discard_pair(&mut g);
    path(&mut g, &["escape"]);
    assert_eq!(play_out(&mut g).finish, "escape");
}

#[test]
fn private_misere_opening_and_no_replay_of_discard() {
    let mut g = Game::new(&context(3, "sochi"), 10);
    path(&mut g, &["bid:15", "pass", "pass"]);
    let kitty = g.view()["kitty"].clone();
    assert_eq!(kitty.as_array().unwrap().len(), 2);
    path(&mut g, &["take"]);
    discard_pair(&mut g);
    assert_eq!(g.view()["open"], json!([]));
    assert_eq!(g.view()["kitty"], kitty);
    let bids = g.view()["bids"].clone();
    assert_eq!(bids.as_array().unwrap().len(), 4);
    let card = g.bot_action();
    g.act(&card).unwrap();
    assert_ne!(g.actor(), g.row.declarer);
    assert_eq!(g.view()["kitty"], kitty);
    assert_eq!(g.view()["open"].as_array().unwrap().len(), 2);
    assert_eq!(g.view()["bids"], bids);
    play_out(&mut g);
}

#[test]
fn blind_hussar_never_shows_both_defense_hands() {
    let mut c = context(2, "sochi");
    c.rules.blind = true;
    let mut g = Game::new(&c, 33);
    path(&mut g, &["bid:15", "pass", "take"]);
    discard_pair(&mut g);
    assert_eq!((g.actor(), g.turn), (1, 2));
    assert_eq!(g.view()["hand"], json!(g.hands[2]));
    for _ in 0..30 {
        assert_eq!(g.view()["open"], json!([]));
        assert_eq!(g.view()["kitty"], json!([]));
        if g.turn == 2 {
            assert_eq!(g.actor(), 1)
        }
        if g.actor() == 0 {
            assert_eq!(g.view()["hand"], json!(g.hands[0]))
        }
        g.act(&g.bot_action()).unwrap();
    }
    assert_eq!(g.result().unwrap().finish, "played");
}

#[test]
fn earned_bombs_exclude_waiting_and_players_who_looked() {
    for n in 2..=6 {
        let mut c = context(n, "sochi");
        c.rules.blind = true;
        let mut g = Game::new(&c, 15);
        path(&mut g, &["pass", "look", "pass"]);
        if n > 2 {
            path(&mut g, &["look", "pass"])
        }
        assert!(g.earned_bombs().is_empty());
        assert_eq!(play_out(&mut g).multiplier, 2);
        assert_eq!(
            g.earned_bombs(),
            if n >= 4 { vec![0, n - 1] } else { vec![0] }
        );
        let mut plain = Game::new(&c, 15);
        for _ in &c.active {
            path(&mut plain, &["look", "pass"])
        }
        assert_eq!(play_out(&mut plain).multiplier, 1);
        assert!(plain.earned_bombs().is_empty());
    }
}

#[test]
fn no_kitty_misere_cannot_reveal_or_take_stock_even_on_canceled_claim() {
    let mut g = Game::new(&context(3, "nk"), 77);
    path(&mut g, &["bid:15", "bid:16", "pass", "bid:21", "pass"]);
    assert!(g.act("take").is_err());
    assert_eq!(g.view()["kitty"], json!([]));
    let initial = g.view();
    g.act("claim").unwrap();
    assert!(g.act("agree").is_err());
    for _ in 0..10 {
        path(&mut g, &["give:1"])
    }
    for _ in 0..2 {
        assert_eq!(g.view()["hand"], json!([]));
        assert_eq!(g.view()["open"], json!([]));
        assert_eq!(g.view()["kitty"], json!([]));
        g.act("agree").unwrap();
    }
    g.act("cancel").unwrap();
    assert_eq!(g.view(), initial);
    let result = play_out(&mut g);
    assert!(result.no_kitty);
    assert_eq!(g.kitty.len(), 2);
}

#[test]
fn dealer_may_inspect_exactly_one_defender() {
 for seat in [1,2] {
    let mut g=Game::new(&context(4,"gdansk"),8);
    path(&mut g,&["bid:0","pass","pass","reject","order:1","pass","half","pass"]);
    assert_eq!(g.view()["hand"],json!([]));
    assert!(g.act("inspect:0").is_err());
    g.act(&format!("inspect:{seat}")).unwrap();
    assert_eq!(g.view()["hand"],json!(g.hands[seat]));
    assert_eq!(g.view_for(0)["hand"],json!(g.hands[0]));
    let mut restored:Game=serde_json::from_value(serde_json::to_value(&g).unwrap()).unwrap();
    for id in ["inspect:1","inspect:2"] {assert!(restored.act(id).is_err());}
    assert_eq!(restored.view(),g.view());
    path(&mut restored,&["return"]);
    assert!(play_out(&mut restored).returned);
 }
}
#[test]
fn ten_choice_is_local_to_gdansk(){
 for profile in ["gdansk","rostov","nk"]{
    let mut g=Game::new(&context(3,profile),4);
    path(&mut g,&["bid:28","pass","pass","take"]);
    discard_pair(&mut g);
    path(&mut g,&["order:31"]);
    if profile=="gdansk" {
        assert_eq!(g.actor(),0);
        let mut other=g.clone();
        path(&mut other,&["ten:whist","whist","whist"]);
        assert_eq!(play_out(&mut other).whist,vec![1,2]);
        path(&mut g,&["ten:check"]);
    }
    assert!(g.act("ten:whist").is_err());
    assert!(g.open);
    let id=g.bot_action();g.act(&id).unwrap();
    assert_eq!(g.view()["open"].as_array().unwrap().len(),2);
    assert!(play_out(&mut g).whist.is_empty());
 }
}
#[test]
fn book_page_five_hold_requires_two_remaining(){
 let mut g=Game::new(&context(3,"sochi"),5);
 path(&mut g,&["bid:0","bid:1","bid:2"]);
 assert!(g.act("hold").is_err());
 path(&mut g,&["bid:3","pass","bid:4","hold"]);
}

#[test]
fn hussar_without_dummy_has_exactly_two_competing_hands() {
    for profile in crate::model::PROFILES {
        for mode in ["play", "misere", "pass"] {
            let mut c = context(2, profile);
            c.rules.no_dummy = true;
            let mut g = Game::new(&c, 73);
            assert_eq!(g.hands.len(), 2);
            assert!(g.hands.iter().all(|h| h.len() == 10));
            assert_eq!((g.kitty.len(), g.undealt.len()), (2, 10));
            assert!(g.view().get("undealt").is_none());
            let reserved = g.undealt.clone();
            if mode == "pass" {
                path(&mut g, &["pass", "pass"]);
                assert_eq!(g.view()["kitty"], json!([]));
            } else {
                let bid = if mode == "misere" { "bid:15" } else { "bid:1" };
                path(&mut g, &[bid, "pass", "take"]);
                discard_pair(&mut g);
                if mode == "play" {
                    path(&mut g, &["order:1", "whist"]);
                }
            }
            assert_eq!(g.actor(), c.active[0]);
            assert_eq!(g.view()["open"], json!([]));
            assert!(g.act(&format!("card:{}", reserved[0])).is_err());
            let row = play_out(&mut g);
            assert_eq!(row.kind, mode);
            assert_eq!(row.tricks.iter().sum::<i32>(), 10);
            assert_eq!(g.undealt, reserved);
            assert_eq!(g.spent.len(), 20);
            assert_eq!(g.completed_tricks.len(), 10);
            assert!(g.completed_tricks.iter().all(|t| t.seat < 2 && !t.label.contains("Болван")));
            assert!(g.valid_deck());
            g.undealt[0] = g.spent[0];
            assert!(!g.valid_deck());
        }
    }
}
