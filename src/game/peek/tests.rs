use super::*;
use crate::{model::Rules, session::Session};

fn start(enabled: bool) -> Session {
    let mut s = Session::create(
        &json!({"names":["A","B","C"],"humans":1,"dealer":2,
        "manual":false,"rules":{"profile":"sochi"},"allow_peek":enabled,"timed":true}),
        7,
    )
    .unwrap();
    let g = s.game.as_mut().unwrap();
    for _ in 0..3 {
        g.act("pass").unwrap();
    }
    assert_eq!(g.actor(), 0);
    s
}

fn peek(target: usize) -> Value {
    json!({"op":"peek_start","target":target,"elapsed_ms":27000})
}

fn finish(held_ms: u64, revealed: bool) -> Value {
    json!({"op":"peek_finish","held_ms":held_ms,"revealed":revealed,"elapsed_ms":27000})
}

#[test]
fn attempts_do_not_touch_play_or_budget_and_are_saved_until_the_next_deal() {
    let initial = start(true);
    let public = initial.view().unwrap();
    assert_eq!(public["peek"], json!({"targets":[1,2]}));
    let g = initial.game.as_ref().unwrap();
    let mut seen = Vec::new();
    let mut caught = 0;
    for seed in 0..30 {
        let mut s = initial.clone();
        s.change(&peek(1), seed).unwrap();
        let pending = s.view().unwrap();
        let card = pending["peek"]["card"].as_u64().unwrap() as u8;
        assert!(g.hands[1].contains(&card));
        let watch = pending["peek"]["watch_ms"].as_u64().unwrap();
        assert!((1250..=2600).contains(&watch));
        assert_eq!(
            pending["peek"],
            json!({"pending":true,"target":1,"card":card,"watch_ms":watch})
        );
        let held = if seed < 10 { watch } else { watch - 1 };
        s.change(&finish(held, true), 0).unwrap();
        let state = s.view().unwrap();
        assert_eq!(state["peek"]["caught"] == true, seed < 10);
        assert!(s.change(&finish(0, false), 0).is_err());
        for field in ["game", "balances", "reserves", "ledger", "deal"] {
            assert_eq!(state[field], public[field]);
        }
        assert_eq!(state["elapsed_ms"], 27000);
        if state["peek"]["caught"] == true {
            caught += 1;
            assert_eq!(state["peek"], json!({"caught":true}));
        } else {
            assert_eq!(state["peek"]["target"], 1);
            let card = state["peek"]["card"].as_u64().unwrap() as u8;
            assert!(g.hands[1].contains(&card));
            seen.push(card);
        }
        let mut restored: Session =
            serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(restored.view().unwrap(), state);
        assert!(restored.change(&peek(2), seed + 1).is_err());
        assert_eq!(restored.view().unwrap(), state);
        let id = restored.game.as_ref().unwrap().bot_action();
        restored
            .change(&json!({"op":"act","id":id,"elapsed_ms":28000}), 0)
            .unwrap();
        assert_eq!(restored.view().unwrap()["reserves"], json!([292000]));
        assert!(restored.change(&peek(2), 1).is_err());
        for _ in 0..2 {
            restored.change(&json!({"op":"bot"}), 0).unwrap();
        }
        if state["peek"]["caught"] == true {
            assert!(restored.change(&peek(2), 1).is_err());
            assert_eq!(restored.view().unwrap()["peek"], json!({"caught":true}));
        } else {
            restored.change(&peek(2), 1).unwrap();
        }
    }
    assert_eq!(caught, 10);
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen, g.hands[1]);
}

#[test]
fn caught_lasts_all_ten_tricks_and_next_deal_is_clean() {
    let mut s = start(true);
    s.change(&peek(1), 0).unwrap();
    s.change(&finish(1251, false), 0).unwrap();
    let mut human_turns = 0;
    while let Some(g) = s.game.as_ref() {
        let cmd = if g.actor() == 0 {
            human_turns += 1;
            let act = json!({"op":"act","id":g.bot_action(),"elapsed_ms":27000});
            assert!(s.change(&peek(2), 1).is_err());
            assert_eq!(s.view().unwrap()["peek"], json!({"caught":true}));
            act
        } else {
            json!({"op":"bot"})
        };
        s.change(&cmd, 42).unwrap();
    }
    assert_eq!(human_turns, 10);
    assert!(s.view().unwrap().get("peek").is_none());
    s.change(&json!({"op":"next"}), 34).unwrap();
    let g = s.game.as_mut().unwrap();
    assert!(g.peek.is_none());
    for _ in 0..3 {
        g.act("pass").unwrap();
    }
    while g.actor() != 0 {
        g.act(&g.bot_action()).unwrap();
    }
    s.change(&peek(1), 1).unwrap();
    assert!(s.view().unwrap()["peek"]["card"].is_number());
}

#[test]
fn reject_forbidden_targets_modes_and_deadlines() {
    let mut disabled = start(false);
    assert!(disabled.change(&peek(1), 2).is_err());
    assert!(disabled.view().unwrap().get("peek").is_none());
    for (humans, manual) in [(2, false), (3, false), (3, true)] {
        let cmd = json!({"names":["A","B","C"],"humans":humans,"dealer":2,
            "manual":manual,"rules":{"profile":"sochi"},"allow_peek":true});
        assert!(Session::create(&cmd, 0).is_err());
    }
    let mut s = start(true);
    let before = s.view().unwrap();
    for invalid in [
        peek(0),
        peek(3),
        peek(999),
        json!({"op":"peek_start","target":1}),
        json!({"op":"peek_start","target":1,"elapsed_ms":320000}),
    ] {
        assert!(s.change(&invalid, 1).is_err());
        assert_eq!(s.view().unwrap(), before);
    }
    let mut g = Game::new(&Context::arrange(Rules::preset("sochi"), 3, 1, 2, 0), 17);
    assert!(g.start_peek(1, 1).is_err());
    for _ in 0..3 {
        g.act("pass").unwrap();
    }
    g.open = true;
    g.row.declarer = 2;
    assert!(g.visible_defense());
    assert!(g.start_peek(1, 1).is_err());
    assert_eq!(g.peek_status().unwrap()["targets"], json!([2]));
    g.row.kind = "play".into();
    g.row.multiplier = 1;
    g.hands[2].truncate(2);
    g.exposed = g.hands[2].clone();
    assert_eq!(g.peek_status().unwrap()["targets"], json!([2]));
    g.start_peek(2, 0).unwrap();
    g.finish_peek(1250, true).unwrap();
    assert_eq!(g.peek_status().unwrap(), json!({"caught":true}));
}

#[test]
fn restart_cancel_timeout_and_clock_save() {
    let mut s = start(true);
    assert!(s.change(&finish(0, false), 0).is_err());
    s.change(&peek(1), 13500).unwrap();
    let pending = s.view().unwrap()["peek"].clone();
    assert_eq!(pending["watch_ms"], 2600);
    s.change(&json!({"op":"clock_save","elapsed_ms":27001}), 0)
        .unwrap();
    let mut restored: Session = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    assert_eq!(restored.view().unwrap()["peek"], pending);
    for invalid in [
        json!({"op":"peek_start","target":2,"elapsed_ms":27001}),
        json!({"op":"peek_finish","held_ms":0,"elapsed_ms":27001}),
        json!({"op":"peek_finish","held_ms":-1,"revealed":true,"elapsed_ms":27001}),
        json!({"op":"peek_finish","held_ms":12,"revealed":true,"elapsed_ms":320000}),
        json!({"op":"act","id":"invalid","elapsed_ms":27001}),
        json!({"op":"timeout","elapsed_ms":27001}),
    ] {
        assert!(restored.change(&invalid, 0).is_err());
        assert_eq!(restored.view().unwrap()["peek"], pending);
    }
    restored
        .change(
            &json!({"op":"peek_finish","held_ms":0,"revealed":false,"elapsed_ms":27001}),
            0,
        )
        .unwrap();
    assert_eq!(restored.view().unwrap()["peek"], json!({"used":true}));
    let id = s.game.as_ref().unwrap().bot_action();
    for action in [
        json!({"op":"act","id":id,"elapsed_ms":27002}),
        json!({"op":"timeout","elapsed_ms":320000}),
    ] {
        let mut next = s.clone();
        next.change(&action, 0).unwrap();
        assert!(matches!(
            next.game.unwrap().peek,
            Some(Attempt::Used { trick: 0 })
        ));
    }
}

#[test]
fn legacy_events_keep_their_original_outcome() {
    for seed in [0, 1] {
        let mut s = start(true);
        s.change(&json!({"op":"peek","target":1,"elapsed_ms":100}), seed)
            .unwrap();
        let peek = s.view().unwrap()["peek"].clone();
        assert_eq!(peek["caught"] == true, seed == 0);
        assert_eq!(peek["card"].is_number(), seed == 1);
    }
}
