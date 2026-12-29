//! External checks of the scoring surface. Expected transfers come from the
//! convention tables, never from engine tariff helpers or the generated model.
use preferans_engine::{
    api::dispatch,
    game::Game,
    model::{Context, ResultRow, Rules, PROFILES},
    score::Ledger,
};
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

fn row(c: &Context, kind: &str) -> ResultRow {
    ResultRow {
        kind: kind.into(),
        level: if kind == "play" { 6 } else { 0 },
        suit: 4,
        declarer: c.active[0],
        finish: "played".into(),
        tricks: vec![0; c.n],
        multiplier: 1,
        ..Default::default()
    }
}

fn reject(c: &Context, ledger: &mut Ledger, r: &ResultRow) {
    let before = ledger.clone();
    let result = ledger.record(c, r);
    assert_eq!(
        *ledger, before,
        "invalid row changed the sheet: {c:?} {r:?}"
    );
    assert!(result.is_err(), "accepted invalid row: {c:?} {r:?}");
}

// Each column is checked first. In the balance check multiply both sides
// by n, so dropping a fractional share in the engine cannot pass undetected.
fn assert_balance(name: &str, sheet: &Ledger, net: &[i64]) {
    let n = sheet.pool.len();
    assert_eq!(net.len(), n);
    assert_eq!(net.iter().copied().map(i128::from).sum::<i128>(), 0);
    let weight = match name {
        "sochi" | "rostov" => 1,
        "peter" | "nk" | "gdansk" => 2,
        _ => panic!("missing reference price for {name}"),
    };
    for (i, &amount) in net.iter().enumerate() {
        let mut due = 0_i128;
        for j in 0..n {
            let pool = i128::from(sheet.pool[i]) - i128::from(sheet.pool[j]);
            let hill = i128::from(sheet.mountain[i]) - i128::from(sheet.mountain[j]);
            let bills = i128::from(sheet.whists[i][j]) - i128::from(sheet.whists[j][i]);
            due += 600 * (weight * pool - hill) + n as i128 * 60 * bills;
        }
        assert_eq!(i128::from(amount) * n as i128, due, "{name} seat {i}");
    }
}

fn verify(c: &Context, r: &ResultRow, expected: &Ledger) {
    let mut actual = Ledger::new(c.n);
    actual.stage = c.stage;
    actual
        .record(c, r)
        .unwrap_or_else(|e| panic!("{c:?} {r:?}: {e}"));
    assert_eq!(&actual, expected, "{c:?} {r:?}");
    let balances = actual.balances(&c.rules);
    assert_balance(&c.rules.profile, expected, &balances);
    actual.audit(&c.rules, &balances).unwrap();
}

fn tables(mut check: impl FnMut(&Context)) {
    for name in PROFILES {
        for n in 2..=6 {
            for dealer in 0..n {
                let c = Context::arrange(Rules::preset(name), n, n, dealer, 0);
                let active: Vec<_> = (1..=n.min(3)).map(|k| (dealer + k) % n).collect();
                assert_eq!(c.active, active);
                check(&c);
            }
        }
    }
}

#[test]
fn ten_tricks_reconstructed_from_public_cards_reach_the_sheet() {
    let mut deals = 0;
    tables(|base| {
        for &without in if base.n == 2 {
            &[false, true][..]
        } else {
            &[false][..]
        } {
            let mut c = base.clone();
            c.rules.no_dummy = without;
            for kind in ["pass", "play", "misere"] {
                let mut g = Game::new(&c, 9123 + deals);
                let width = if c.n == 2 && (kind == "pass" || without) {
                    2
                } else {
                    3
                };
                g.act(match kind {
                    "pass" => "pass",
                    "play" => "bid:0",
                    _ => "bid:15",
                })
                .unwrap();
                for _ in 1..c.active.len() {
                    g.act("pass").unwrap();
                }
                if kind != "pass" {
                    if g.view()["phase"] == "invite" {
                        g.act("alone").unwrap();
                    }
                    g.act("take").unwrap();
                    for _ in 0..2 {
                        g.act(&g.bot_action()).unwrap();
                    }
                    if kind == "play" {
                        g.act("order:0").unwrap();
                        for _ in 1..c.active.len() {
                            g.act("whist").unwrap();
                        }
                    }
                }
                let mut wins = vec![0; c.n];
                let mut seen = [false; 32];
                for trick in 0..10 {
                    for _ in 0..width {
                        let move_id = g.bot_action();
                        assert!(move_id.starts_with("card:"), "{move_id}");
                        g.act(&move_id).unwrap();
                    }
                    let state = g.view();
                    let cards: Vec<_> = state["last"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|play| {
                            let id = play["card"].as_u64().unwrap() as usize;
                            assert!(!seen[id]);
                            seen[id] = true;
                            (play["seat"].as_u64().unwrap() as usize, id / 8, id % 8)
                        })
                        .collect();
                    let stock = kind == "pass" && c.rules.reveal_pass && c.n > 2 && trick < 2;
                    assert_eq!(cards.len(), width + usize::from(stock));
                    let players = &cards[usize::from(stock && c.n == 3)..];
                    let suit = if kind == "play" && players.iter().any(|p| p.1 == 0) {
                        0
                    } else if players.iter().any(|p| p.1 == cards[0].1) {
                        cards[0].1
                    } else {
                        players[0].1
                    };
                    let owner = players
                        .iter()
                        .filter(|p| p.1 == suit)
                        .max_by_key(|p| p.2)
                        .unwrap()
                        .0;
                    let winner = if c.n == 2 && owner == 2 {
                        c.active[1]
                    } else {
                        owner
                    };
                    wins[winner] += 1;
                    assert_eq!(state["last_winner"], winner);
                    assert_eq!(state["tricks"], json!(wins));
                }
                let result = g.result().unwrap();
                assert_eq!(result.kind, kind);
                assert_eq!(result.tricks, wins);
                let mut sheet = Ledger::new(c.n);
                sheet.record(&c, &result).unwrap();
                assert_balance(&c.rules.profile, &sheet, &sheet.balances(&c.rules));
                deals += 1;
            }
        }
    });
    eprintln!("checked {deals} digital deals from bids to all ten tricks");
}

#[test]
fn all_pass_profiles_rotate_over_every_distribution_and_stage() {
    let mut cases = 0;
    tables(|base| {
        let mut c = base.clone();
        let name = c.rules.profile.clone();
        let prices: &[i64] = match name.as_str() {
            "sochi" | "rostov" => &[2],
            _ => &[4, 8, 12],
        };
        let mut seats = c.active.clone();
        let has_stock = c.n >= 4 && name != "rostov";
        if has_stock {
            seats.push(c.dealer);
        }
        for (stage, price) in prices.iter().copied().enumerate() {
            c.stage = stage;
            for stock in 0..=if has_stock { 2 } else { 0 } {
                for a in 0..=10 - stock {
                    for b in 0..=10 - stock - a {
                        let last = 10 - stock - a - b;
                        if c.n == 2 && last != 0 {
                            continue;
                        }
                        let mut r = row(&c, "pass");
                        for (&seat, won) in seats.iter().zip([a, b, last, stock]) {
                            r.tricks[seat] = won;
                        }
                        let mut expected = Ledger::new(c.n);
                        expected.stage = (stage + 1).min(prices.len() - 1);
                        let least = seats.iter().map(|&s| r.tricks[s]).min().unwrap();
                        for &s in &seats {
                            let taken = r.tricks[s];
                            if name == "rostov" {
                                let minima: Vec<_> = seats
                                    .iter()
                                    .copied()
                                    .filter(|&i| r.tricks[i] == least)
                                    .collect();
                                if taken > least {
                                    for &winner in &minima {
                                        expected.whists[winner][s] = i64::from(taken)
                                            * if minima.len() == 1 { 10 } else { 5 };
                                    }
                                }
                            } else {
                                expected.mountain[s] = price * i64::from(taken - least);
                            }
                            if taken == 0 && !(has_stock && s == c.dealer) {
                                match name.as_str() {
                                    "sochi" => expected.mountain[s] = -2,
                                    "peter" => expected.mountain[s] = -2 * price,
                                    "rostov" => expected.pool[s] = 2,
                                    "nk" | "gdansk" => expected.pool[s] = 4,
                                    _ => unreachable!(),
                                }
                            }
                        }
                        verify(&c, &r, &expected);
                        cases += 1;
                    }
                }
            }
        }
    });
    eprintln!("checked {cases} all-pass rows");
}

#[test]
fn misere_each_declarer_and_legal_partnership() {
    tables(|c| {
        for (pos, &declarer) in c.active.iter().enumerate() {
            let defender = c.active[(pos + 1) % c.active.len()];
            let rate = match c.rules.profile.as_str() {
                "sochi" | "rostov" => 20,
                _ => 40,
            };
            for won in 0..=10 {
                let mut r = row(c, "misere");
                r.declarer = declarer;
                r.tricks[declarer] = won;
                r.tricks[defender] = 10 - won;
                for shared in [false, true] {
                    r.shared = shared;
                    if shared && !(c.n == 4 && matches!(c.rules.profile.as_str(), "nk" | "gdansk"))
                    {
                        reject(c, &mut Ledger::new(c.n), &r);
                        continue;
                    }
                    let mut expected = Ledger::new(c.n);
                    let owners = if shared {
                        vec![declarer, c.dealer]
                    } else {
                        vec![declarer]
                    };
                    for &seat in &owners {
                        if won == 0 {
                            expected.pool[seat] = 20 / owners.len() as i64;
                        } else {
                            expected.mountain[seat] = i64::from(won) * rate / owners.len() as i64;
                        }
                    }
                    verify(c, &r, &expected);
                }
            }
        }
    });
}

// Prices per trick, remises for the defence and per-opponent compensation
// are different columns in the three tariff tables. All are in half-points.
fn reference_rates(name: &str, stake: i64) -> (i64, i64, i64) {
    match name {
        "sochi" => (stake, stake, 0),
        "rostov" => (stake, stake / 2, 20),
        "peter" | "nk" | "gdansk" => (2 * stake, stake, 2 * stake),
        _ => unreachable!(),
    }
}

#[test]
fn all_levels_all_distributions_solo_pair_and_checked_ten() {
    let mut cases = 0;
    tables(|c| {
        let name = c.rules.profile.as_str();
        for (pos, &declarer) in c.active.iter().enumerate() {
            let a = c.active[(pos + 1) % c.active.len()];
            let b = c.active[(pos + 2) % c.active.len()];
            for (level, stake, quota) in [(6, 4, 4), (7, 8, 2), (8, 12, 1), (9, 16, 1), (10, 20, 1)]
            {
                let (rate, liability, consolation) = reference_rates(name, stake);
                let mut options = vec![vec![a]];
                if c.n >= 3 {
                    options.extend([vec![b], vec![a, b]]);
                }
                if level == 10 {
                    match name {
                        "rostov" | "nk" => options = vec![vec![]],
                        "gdansk" => options.push(vec![]),
                        _ => {}
                    }
                }
                for defenders in options {
                    for won in 0..=10 {
                        let total = 10 - won;
                        for first in if c.n == 2 { total..=total } else { 0..=total } {
                            let mut r = row(c, "play");
                            r.level = level;
                            r.whist = defenders.clone();
                            r.declarer = declarer;
                            r.tricks[declarer] = won;
                            r.tricks[a] = first;
                            if c.n > 2 {
                                r.tricks[b] = total - first;
                            }
                            let mut expected = Ledger::new(c.n);
                            let missed = i64::from((level - won).max(0));
                            if missed == 0 {
                                expected.pool[declarer] = stake;
                            }
                            expected.mountain[declarer] = rate * missed;
                            match defenders.as_slice() {
                                [] => {}
                                &[solo] => {
                                    if missed > 0
                                        && c.n > 2
                                        && matches!(name, "peter" | "nk" | "gdansk")
                                    {
                                        expected.whists[a][declarer] = rate * i64::from(total) / 2;
                                        expected.whists[b][declarer] = rate * i64::from(total) / 2;
                                    } else {
                                        expected.whists[solo][declarer] = rate * i64::from(total);
                                    }
                                    expected.mountain[solo] =
                                        liability * i64::from((quota - total).max(0));
                                }
                                &[left, right] => {
                                    expected.whists[left][declarer] = rate * i64::from(first);
                                    expected.whists[right][declarer] =
                                        rate * i64::from(total - first);
                                    if total < quota {
                                        if quota == 1 {
                                            expected.mountain[right] = liability;
                                        } else {
                                            for s in [left, right] {
                                                expected.mountain[s] = liability
                                                    * i64::from((quota / 2 - r.tricks[s]).max(0));
                                            }
                                        }
                                    }
                                }
                                _ => unreachable!(),
                            }
                            if !defenders.is_empty() || name == "rostov" {
                                for s in 0..c.n {
                                    if s != declarer && (c.active.contains(&s) || s == c.dealer) {
                                        expected.whists[s][declarer] += missed * consolation;
                                    }
                                }
                            }
                            verify(c, &r, &expected);
                            cases += 1;
                        }
                    }
                }
            }
        }
    });
    eprintln!("checked {cases} played contracts");
}

#[test]
fn half_escape_and_stock_belong_to_the_correct_seats() {
    tables(|c| {
        let name = c.rules.profile.as_str();
        let d = c.active[0];
        let (rate, _, _) = reference_rates(name, 4);
        let mut r = row(c, "play");
        r.finish = "half".into();
        let last = *c.active.last().unwrap();
        r.whist = vec![last];
        let mut expected = Ledger::new(c.n);
        expected.pool[d] = 4;
        expected.whists[last][d] = rate * 2;
        verify(c, &r, &expected);
        r.whist.clear();
        r.finish = "escape".into();
        let club = matches!(name, "nk" | "gdansk");
        if club {
            let mut lost = Ledger::new(c.n);
            lost.mountain[d] = rate * 3;
            verify(c, &r, &lost);
        } else {
            reject(c, &mut Ledger::new(c.n), &r);
        }
        r.finish = "conceded".into();
        for premium in [-1, 0, 1, 2, 3] {
            r.kitty = premium;
            let legal = match (name, premium) {
                (_, 0) => true,
                ("rostov", _) => c.n >= 3,
                ("sochi", 1..=3) => c.n >= 3,
                ("nk", 1..=3) => c.n == 3,
                ("nk", -1) | ("gdansk", _) => c.n == 4,
                _ => false,
            };
            if !legal {
                reject(c, &mut Ledger::new(c.n), &r);
                continue;
            }
            let mut stock = Ledger::new(c.n);
            stock.pool[d] = 4;
            if premium == -1 && club {
                stock.mountain[c.dealer] = 4;
            } else if premium != 0 {
                let price = if name == "rostov" { 20 } else { rate };
                let providers = if c.n >= 4 {
                    vec![c.dealer]
                } else {
                    c.active[1..].to_vec()
                };
                for &s in &providers {
                    if premium == -1 {
                        stock.whists[d][s] = 20 / providers.len() as i64;
                    } else {
                        stock.whists[s][d] = price * i64::from(premium) / providers.len() as i64;
                    }
                }
            }
            verify(c, &r, &stock);
        }
    });
}

#[test]
fn a_substituted_waiting_seat_cannot_collect_a_pool_award() {
    for n in 5..=6 {
        for dealer in 0..n {
            let mut c = Context::arrange(Rules::preset("sochi"), n, n, dealer, 0);
            c.active[0] = (dealer + 4) % n;
            let mut r = row(&c, "play");
            r.finish = "conceded".into();
            reject(&c, &mut Ledger::new(n), &r);
        }
    }
}

#[test]
fn guest_audit_refuses_impossible_stages_even_if_all_balances_are_zero() {
    for name in PROFILES {
        let rules = Rules::preset(name);
        let mut ledger = Ledger::new(6);
        let run = |rules: &Rules, l: &Ledger| {
            let cmd = json!({"op":"audit_table","rules":rules,"ledger":l,
                             "balances":[0,0,0,0,0,0]});
            let out: Value =
                serde_json::from_str(&dispatch(String::new(), cmd.to_string())).unwrap();
            out["ok"].as_bool().unwrap()
        };
        assert!(run(&rules, &ledger));
        ledger.stage = rules.starts.len().max(rules.progress.len());
        assert!(
            !run(&rules, &ledger),
            "{name} accepted stage {}",
            ledger.stage
        );
        if name == "sochi" {
            let mut custom = rules.clone();
            custom.progress = vec![1, 2];
            ledger.stage = 2;
            assert!(run(&custom, &ledger), "third pass repeats price two");
            ledger.stage = 3;
            assert!(!run(&custom, &ledger), "fourth pass must restart");
        }
        ledger.stage = 0;
        let mut bad_rules = rules.clone();
        bad_rules.no_dummy = true;
        assert!(
            !run(&bad_rules, &ledger),
            "six seats with hussar-only option"
        );
        let invalid = Context::arrange(bad_rules, 6, 6, 5, 0);
        let mut r = row(&invalid, "pass");
        r.tricks[0] = 10;
        reject(&invalid, &mut ledger, &r);
        ledger.bombs[4] = 2;
        assert!(
            !run(&rules, &ledger),
            "blind bonus with blind play disabled"
        );
        let invalid = Context::arrange(rules.clone(), 6, 6, 5, 0);
        reject(&invalid, &mut ledger, &r);
        let mut valid = rules.clone();
        valid.blind = true;
        assert!(run(&valid, &ledger));
    }
}

#[test]
fn rejected_distributions_and_late_overflow_leave_every_column_untouched() {
    tables(|c| {
        let mut sheet = Ledger::new(c.n);
        let d = c.active[0];
        let w = c.active[1];
        sheet.pool[d] = 3;
        sheet.mountain[w] = -1;
        sheet.whists[w][d] = 1_000_000_000;
        let mut r = row(c, "play");
        r.whist = vec![w];
        r.tricks[d] = 6;
        r.tricks[w] = 4;
        // The bill overflows the accepted sheet range after the row is checked.
        reject(c, &mut sheet, &r);
        sheet.whists[w][d] = 1;
        for bad in [3, 5, -1, 11] {
            r.tricks[w] = bad;
            reject(c, &mut sheet, &r);
        }
        r.tricks[w] = 4;
        let mut stale = c.clone();
        stale.stage = 1;
        reject(&stale, &mut sheet, &r);
        if c.n >= 4 {
            r.tricks[w] = 3;
            r.tricks[c.dealer] = 1;
            reject(c, &mut sheet, &r);
            r.kind = "pass".into();
            r.whist.clear();
            r.level = 0;
            r.tricks[w] = 1;
            r.tricks[c.dealer] = 3;
            reject(c, &mut sheet, &r);
        }
    });
}

#[test]
fn assistance_does_not_target_nearer_waiting_seats_and_conserves_excess() {
    for name in ["sochi", "rostov"] {
        for n in 5..=6 {
            for dealer in 0..n {
                let c = Context::arrange(Rules::preset(name), n, n, dealer, 0);
                let mut sheet = Ledger::new(n);
                let [a, b, d]: [usize; 3] = c.active.clone().try_into().unwrap();
                sheet.pool.fill(39);
                sheet.pool[d] = 40;
                sheet.pool[dealer] = 38;
                sheet.pool[a] = 36;
                sheet.pool[b] = 38;
                let mut r = row(&c, "play");
                r.declarer = d;
                r.level = 9;
                r.finish = "conceded".into();
                let mut expected = sheet.clone();
                for (s, bill) in [(dealer, 20), (b, 20), (a, 40)] {
                    expected.pool[s] = 40;
                    expected.whists[d][s] = bill;
                }
                expected.mountain[d] = -8;
                sheet.record(&c, &r).unwrap();
                assert_eq!(sheet, expected);
                assert_balance(name, &expected, &sheet.balances(&c.rules));
                assert!(!sheet.complete(&c.rules));
            }
        }
    }
}

// Use the very same serialized operations as the mobile secretary. A fresh
// directory is created under Cargo's fixture area, with no personal games.
struct Db(PathBuf);
impl Db {
    fn new(case: &str) -> Self {
        let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("settle-{case}-{}", std::process::id()));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn send(&self, id: &str, mut command: Value, ok: bool) -> Value {
        command["game"] = json!(id);
        let v: Value = serde_json::from_str(&dispatch(
            self.0.to_str().unwrap().into(),
            command.to_string(),
        ))
        .unwrap();
        assert_eq!(v["ok"], ok, "{command}: {v}");
        v
    }
}
impl Drop for Db {
    fn drop(&mut self) {
        fs::remove_file(self.0.join("preferans.sqlite")).unwrap();
        fs::remove_dir(&self.0).unwrap();
    }
}

fn check_view(view: &Value, name: &str, sheet: &Ledger) {
    assert_eq!(view["ledger"], json!(sheet));
    let balances: Vec<i64> = serde_json::from_value(view["balances"].clone()).unwrap();
    assert_balance(name, sheet, &balances);
    assert_eq!(view["total"], view["balances"]);
    assert_eq!(view["audited"], true);
}

#[test]
fn hussar_dummy_does_not_change_the_all_pass_lead() {
    let db = Db::new("hussar");
    for (id, without) in [("without", true), ("with", false)] {
        let send = |command, ok| db.send(id, command, ok);
        let start = send(
            json!({"op":"new","token":"new","rev":0,"names":["P1","P2"],
            "humans":2,"manual":true,"dealer":1,
            "rules":{"profile":"sochi","no_dummy":without}}),
            true,
        );
        let card = |rev: u32, seat: usize, number: u8| {
            json!({"op":"event","rev":rev,"token":format!("card-{rev}"),
            "event":{"type":"card","kind":"pass","suit":4,"seat":seat,"card":number}})
        };
        send(card(1, 1, 7), false);
        assert_eq!(send(json!({"op":"load"}), true)["state"], start["state"]);
        send(card(1, 0, 0), true);
        let trick = send(card(2, 1, 7), true);
        assert_eq!(trick["state"]["draft"][2]["seat"], 1);
        send(card(3, 0, 1), false);
        assert_eq!(send(json!({"op":"load"}), true)["state"], trick["state"]);
        send(card(3, 1, 1), true);
        send(card(4, 0, 6), true);
        let saved = send(
            json!({"op":"record","rev":5,"token":"save","penalties":[0,0],
            "row":{"kind":"pass","tricks":[4,6],"finish":"played","multiplier":1,"suit":4}}),
            true,
        );
        assert_eq!(saved["state"]["ledger"]["mountain"], json!([0, 4]));
        assert_eq!(send(json!({"op":"replay"}), true)["verified"], 6);
    }
}

#[test]
fn secretary_preview_penalties_correction_close_and_replay_through_sqlite() {
    let db = Db::new("matrix");
    for name in PROFILES {
        for n in 2..=6 {
            let id = format!("{name}-{n}");
            let names: Vec<_> = (1..=n).map(|s| format!("P{s}")).collect();
            let send = |command| db.send(&id, command, true);
            let create = send(
                json!({"op":"new","token":"start","rev":0,"names":names,"humans":n,
                "dealer":n-1,"manual":true,"rules":{"profile":name,"penalties":true}}),
            );
            let context = Context::arrange(Rules::preset(name), n, n, n - 1, 0);
            let mut r = row(&context, "play");
            r.finish = "conceded".into();
            let mut penalties = vec![0; n];
            penalties[1] = 1;
            let mut expected = Ledger::new(n);
            expected.pool[0] = 4;
            expected.mountain[1] = 1;
            let record =
                json!({"op":"record","rev":1,"token":"entry","penalties":penalties,"row":r});
            let mut preview = record.clone();
            preview["preview"] = json!(true);
            check_view(&send(preview)["preview"], name, &expected);
            assert_eq!(send(json!({"op":"load"}))["state"], create["state"]);
            let first = send(record.clone());
            check_view(&first["state"], name, &expected);
            assert_eq!(send(record)["state"], first["state"]);
            penalties[1] = 0;
            penalties[0] = 200;
            r.level = 7;
            let correction = json!({"op":"correct","index":0,"rev":2,"token":"change","penalties":penalties,"row":r});
            let mut invalid = correction.clone();
            invalid["penalties"][0] = json!(201);
            db.send(&id, invalid, false);
            let mut invalid = correction.clone();
            invalid["row"]["tricks"][0] = json!(10);
            invalid["row"]["tricks"][1] = json!(1);
            invalid["row"]["finish"] = json!("played");
            invalid["row"]["whist"] = json!([1]);
            db.send(&id, invalid, false);
            let intact = send(json!({"op":"load"}));
            assert_eq!(intact["state"], first["state"]);
            assert_eq!(intact["rev"], 2);
            expected.pool[0] = 8;
            expected.mountain[1] = 0;
            expected.mountain[0] = 200;
            let revised = send(correction);
            check_view(&revised["state"], name, &expected);
            assert_eq!(revised["state"]["history"].as_array().unwrap().len(), 1);
            let closed = send(json!({"op":"close","rev":3,"token":"end"}));
            assert_eq!(closed["state"]["closed"], true);
            check_view(&closed["state"], name, &expected);
            assert_eq!(send(json!({"op":"load"}))["state"], closed["state"]);
            assert_eq!(send(json!({"op":"replay"}))["verified"], 4);
        }
    }
}
