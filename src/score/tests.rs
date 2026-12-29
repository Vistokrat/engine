use super::*;

#[test]
fn scored_tricks_checks_the_last_seat_and_rejects_bad_totals_atomically() {
    use crate::scored_tricks::scored_tricks;
    assert_eq!(scored_tricks(&[]), 0);
    assert_eq!(scored_tricks(&[10; 6]), 60);
    for n in 2..=6 {
        let c = Context::arrange(Rules::preset("sochi"), n, n, n - 2, 0);
        let mut ledger = Ledger::new(n);
        let mut r = passage(&vec![0; n], "pass");
        r.tricks[n - 1] = 10;
        assert_eq!(scored_tricks(&r.tricks), 10);
        ledger.record(&c, &r).unwrap();
        let before = ledger.clone();
        for invalid in [1, -1, 11, i32::MAX] {
            r.tricks[0] = invalid;
            assert!(ledger.record(&c, &r).is_err());
            assert_eq!(ledger, before);
        }
        r.tricks.clear();
        assert!(ledger.record(&c, &r).is_err());
        assert_eq!(ledger, before);
    }
}

fn table(profile: &str, n: usize) -> Context {
    Context::arrange(Rules::preset(profile), n, n, n - 1, 0)
}

fn play(tricks: &[i32]) -> ResultRow {
    ResultRow {
        kind: "play".into(),
        level: 6,
        suit: 3,
        declarer: 0,
        tricks: tricks.to_vec(),
        whist: vec![1, 2],
        finish: "played".into(),
        multiplier: 1,
        ..Default::default()
    }
}

fn passage(tricks: &[i32], kind: &str) -> ResultRow {
    ResultRow {
        kind: kind.into(),
        level: 0,
        suit: 4,
        whist: vec![],
        ..play(tricks)
    }
}

fn one(profile: &str, r: ResultRow) -> Ledger {
    let c = table(profile, r.tricks.len());
    let mut l = Ledger::new(c.n);
    l.record(&c, &r).unwrap();
    assert_eq!(l.balances(&c.rules).iter().sum::<i64>(), 0);
    l
}

#[test]
fn secretary_reference_outcome_is_exact_and_directional() {
    let six = play(&[6, 2, 2]);
    let a = one("sochi", six.clone());
    let b = one("peter", six);
    assert_eq!(a.pool, vec![4, 0, 0]);
    assert_eq!(a.whists[1], vec![8, 0, 0]);
    assert_eq!(a.whists[0], vec![0, 0, 0]);
    let left = a.balances(&Rules::preset("sochi"));
    let right = b.balances(&Rules::preset("peter"));
    assert_eq!(left, vec![640, -320, -320]);
    assert_eq!(right, vec![1280, -640, -640]);
    assert_eq!(
        left.iter()
            .zip(right)
            .map(|(x, y)| x + y)
            .collect::<Vec<_>>(),
        [1920, -960, -960]
    );
}

#[test]
fn closed_and_open_profiles_use_different_goals() {
    let mut l = Ledger::new(3);
    l.pool = vec![80, 40, 0];
    assert!(l.complete(&Rules::preset("peter")));
    assert!(!l.complete(&Rules::preset("sochi")));
    l.pool.fill(40);
    assert!(l.complete(&Rules::preset("sochi")));
    assert!(!l.complete(&Rules::preset("nk")));
    assert!(!l.complete(&Rules::preset("gdansk")));
}

#[test]
fn late_rejection_does_not_change_any_column() {
    let c = table("sochi", 3);
    let mut l = Ledger::new(3);
    l.whists[2][0] = LIMIT;
    let old = l.clone();
    assert!(l.record(&c, &play(&[6, 2, 2])).is_err());
    assert_eq!(l, old);
    l.whists[2][0] = 0;
    for bad in [
        play(&[6, 2, 3]),
        play(&[6, 2]),
        play(&[-1, 10, 1]),
        ResultRow {
            declarer: usize::MAX,
            ..play(&[6, 2, 2])
        },
        ResultRow {
            whist: vec![1, 1],
            ..play(&[6, 2, 2])
        },
        ResultRow {
            whist: vec![1, 0],
            ..play(&[6, 2, 2])
        },
        ResultRow {
            whist: vec![1, 3],
            ..play(&[6, 2, 2])
        },
        ResultRow {
            level: 11,
            ..play(&[6, 2, 2])
        },
        ResultRow {
            finish: "half".into(),
            ..play(&[6, 2, 2])
        },
        ResultRow {
            finish: "escape".into(),
            whist: vec![],
            ..play(&[0, 0, 0])
        },
        ResultRow {
            multiplier: 2,
            ..play(&[6, 2, 2])
        },
        ResultRow {
            tricks: vec![0, 0, 0],
            ..passage(&[0, 0, 0], "pass")
        },
    ] {
        assert!(l.record(&c, &bad).is_err(), "{bad:?}");
        assert_eq!(l, Ledger::new(3));
    }
    l.whists[1][1] = 1;
    assert!(l.validate(3).is_err());
    l.whists[1].clear();
    assert!(l.validate(3).is_err());
}

#[test]
fn amnesty_uses_raw_tricks_for_zero_and_excludes_waiting_seats() {
    assert_eq!(
        one("sochi", passage(&[2, 1, 5, 2], "pass")).mountain,
        [2, 0, 8, 2]
    );
    let six = one("sochi", passage(&[2, 1, 5, 0, 0, 2], "pass"));
    assert_eq!(six.mountain, [2, 0, 8, 0, 0, 2]);
    let zero = one("peter", passage(&[0, 4, 6, 0], "pass"));
    assert_eq!(zero.mountain, [-8, 16, 24, 0]);
    let club = one("gdansk", passage(&[0, 4, 6, 0], "pass"));
    assert_eq!(club.pool, [4, 0, 0, 0]);
    assert_eq!(club.mountain, [0, 16, 24, 0]);
}

#[test]
fn rostov_pass_minima_split_only_the_losers_tricks() {
    let r = one("rostov", passage(&[2, 2, 6], "pass"));
    assert_eq!(r.whists, [vec![0, 0, 30], vec![0, 0, 30], vec![0, 0, 0]]);
    let mut l = Ledger::new(4);
    let c = table("rostov", 4);
    l.mountain[0] = 4;
    l.record(&c, &passage(&[0, 0, 10, 0], "pass")).unwrap();
    assert_eq!(l.mountain, [2, 0, 0, 0]);
    assert_eq!(l.pool, [0, 2, 0, 0]);
    assert!(l.record(&c, &passage(&[2, 2, 5, 1], "pass")).is_err());
}

#[test]
fn peter_progression_and_failed_exit_vs_club_exit() {
    for profile in ["peter", "nk"] {
        let mut c = table(profile, 3);
        let mut l = Ledger::new(3);
        l.record(&c, &passage(&[4, 3, 3], "pass")).unwrap();
        assert_eq!(l.stage, 1);
        c.stage = 1;
        assert!(l.record(&c, &play(&[6, 2, 2])).is_err());
        l.record(
            &c,
            &ResultRow {
                level: 7,
                ..play(&[6, 2, 2])
            },
        )
        .unwrap();
        if profile == "nk" {
            assert_eq!(l.stage, 0);
        } else {
            assert_eq!(l.stage, 1);
            l.record(&c, &passage(&[0, 5, 5], "misere")).unwrap();
            assert_eq!(l.stage, 1);
            l.record(&c, &passage(&[4, 3, 3], "pass")).unwrap();
            assert_eq!(l.stage, 2);
            c.stage = 2;
            l.record(
                &c,
                &ResultRow {
                    level: 8,
                    whist: vec![],
                    finish: "conceded".into(),
                    ..play(&[0, 0, 0])
                },
            )
            .unwrap();
            assert_eq!(l.stage, 2);
            l.record(
                &c,
                &ResultRow {
                    level: 7,
                    ..play(&[7, 2, 1])
                },
            )
            .unwrap();
            assert_eq!(l.stage, 0);
        }
    }
}

#[test]
fn hussar_dummy_has_no_balance_and_rostov_check_only_pays_consolation() {
    let l = one(
        "sochi",
        ResultRow {
            whist: vec![1],
            ..play(&[6, 4])
        },
    );
    assert_eq!(l.whists, [vec![0, 0], vec![16, 0]]);
    let checked = one(
        "rostov",
        ResultRow {
            level: 10,
            whist: vec![],
            ..play(&[9, 0, 1])
        },
    );
    assert_eq!(checked.mountain, [20, 0, 0]);
    assert_eq!(checked.whists,[vec![0,0,0],vec![20,0,0],vec![20,0,0]]);
}

#[test]
fn single_whist_dealer_return_and_compensation() {
    let r = ResultRow {
        whist: vec![1],
        ..play(&[5, 3, 2, 0])
    };
    let peter = one("peter", r.clone());
    assert_eq!(peter.mountain, [8, 0, 0, 0]);
    assert_eq!(
        peter.whists.iter().map(|w| w[0]).collect::<Vec<_>>(),
        [0, 28, 28, 8]
    );
    let rostov = one("rostov", r.clone());
    assert_eq!(
        rostov.whists.iter().map(|w| w[0]).collect::<Vec<_>>(),
        [0, 40, 20, 20]
    );
    let dealer = one(
        "peter",
        ResultRow {
            whist: vec![3],
            returned: true,
            ..r
        },
    );
    assert_eq!(dealer.whists[3][0], 64);
    assert_eq!(dealer.whists[1][0], 0);
    assert_eq!(dealer.whists[2][0], 0);
}

#[test]
fn partial_responsibility_split_and_second_defender() {
    let r = ResultRow {
        level: 8,
        ..play(&[10, 0, 0])
    };
    assert_eq!(one("sochi", r.clone()).mountain, [0, 0, 12]);
    assert_eq!(one("peter", r.clone()).mountain, [0, 0, 12]);
    assert_eq!(one("rostov", r.clone()).mountain, [0, 0, 6]);
    let mut c = table("rostov", 3);
    c.rules.second_responsible = false;
    let mut l = Ledger::new(3);
    l.record(&c, &r).unwrap();
    assert_eq!(l.mountain, [0, 3, 3]);
}

#[test]
fn help_is_clockwise_then_fills_next_seat_and_avoids_deficient_defender() {
    let c = table("sochi", 3);
    let mut l = Ledger::new(3);
    l.pool = vec![40, 38, 38];
    l.record(&c, &play(&[6, 2, 2])).unwrap();
    assert_eq!(l.pool, [40, 40, 40]);
    assert_eq!(l.whists[0], [0, 20, 20]);
    let mut second = Ledger::new(3);
    second.pool = vec![40, 38, 38];
    second.record(&c, &play(&[7, 1, 2])).unwrap();
    assert_eq!(second.mountain, [-4, 4, 0]);
    assert_eq!(second.pool, [40, 38, 38]);
}

#[test]
fn misere_half_surrender_and_talon_are_separate_events() {
    let r = one("sochi", passage(&[1, 5, 4], "misere"));
    assert_eq!(r.mountain, [20, 0, 0]);
    let shared = one(
        "gdansk",
        ResultRow {
            shared: true,
            ..passage(&[0, 4, 6, 0], "misere")
        },
    );
    assert_eq!(shared.pool, [10, 0, 0, 10]);
    let half = one(
        "sochi",
        ResultRow {
            whist: vec![2],
            finish: "half".into(),
            ..play(&[0, 0, 0])
        },
    );
    assert_eq!(half.pool, [4, 0, 0]);
    assert_eq!(half.whists[2][0], 8);
    let escape = one(
        "nk",
        ResultRow {
            finish: "escape".into(),
            whist: vec![],
            ..play(&[0, 0, 0])
        },
    );
    assert_eq!(escape.mountain, [24, 0, 0]);
    let rejected = one(
        "rostov",
        ResultRow {
            kitty: -1,
            ..play(&[6, 2, 2])
        },
    );
    assert_eq!(rejected.whists[0], [0, 10, 10]);
    let premium = one(
        "sochi",
        ResultRow {
            kitty: 3,
            ..play(&[6, 2, 2])
        },
    );
    assert_eq!(premium.whists[1][0], 14);
    assert_eq!(premium.whists[2][0], 14);
}

#[test]
fn sochi_with_two_prices_still_resets_after_three_passes() {
    let mut c = table("sochi", 3);
    c.rules.progress = vec![1, 2];
    c.rules.starts = vec![6, 7];
    let mut l = Ledger::new(3);
    for (stage, price) in [(1, 1), (2, 2), (0, 2), (1, 1)] {
        let before = l.mountain[0];
        c.stage = l.stage;
        l.record(&c, &passage(&[4, 3, 3], "pass")).unwrap();
        assert_eq!(l.stage, stage);
        assert_eq!(l.mountain[0] - before, price * 2);
    }
}

#[test]
fn manual_misere_respects_the_current_auction_floor() {
    let mut c = table("peter", 3);
    c.rules.starts = vec![6, 8, 9];
    let mut l = Ledger::new(3);
    for _ in 0..2 {
        l.record(&c, &passage(&[4, 3, 3], "pass")).unwrap();
        c.stage = l.stage;
    }
    let old = l.clone();
    assert!(l.record(&c, &passage(&[0, 4, 6], "misere")).is_err());
    assert_eq!(l, old);
}

#[test]
fn protect_liability_order_and_half_whist_rights() {
    let c = table("sochi", 3);
    let mut l = Ledger::new(3);
    let reversed = ResultRow {
        whist: vec![2, 1],
        level: 8,
        ..play(&[10, 0, 0])
    };
    assert!(l.record(&c, &reversed).is_err());
    let first = ResultRow {
        whist: vec![1],
        finish: "half".into(),
        ..play(&[0, 0, 0])
    };
    assert!(l.record(&c, &first).is_err());
    let second_return = ResultRow {
        whist: vec![2],
        returned: true,
        ..play(&[6, 2, 2])
    };
    assert!(l.record(&c, &second_return).is_err());
    assert_eq!(l, Ledger::new(3));
    let peter = table("peter", 3);
    l.record(&peter, &first).unwrap();
    l.record(&peter, &second_return).unwrap();
    let clockwise = ResultRow {
        declarer: 1,
        level: 8,
        whist: vec![2, 0],
        ..play(&[0, 10, 0])
    };
    l.record(&peter, &clockwise).unwrap();
    assert_eq!(l.mountain, [12, 0, 0]);
}

#[test]
fn blind_bonus_is_earned_and_consumed_exactly_once() {
    let mut c = table("sochi", 4);
    c.rules.blind = true;
    let mut ledger = Ledger::new(4);
    let mut row = play(&[6, 2, 2, 0]);
    row.multiplier = 8;
    assert!(ledger.record(&c, &row).is_err());
    let mut pass = passage(&[3, 3, 3, 1], "pass");
    pass.multiplier = 2;
    pass.dark_passers = vec![0];
    ledger.record(&c, &pass).unwrap();
    assert_eq!(ledger.bombs, [2, 1, 1, 2]);
    row.multiplier = 1;
    ledger.record(&c, &row).unwrap();
    assert_eq!(ledger.pool[0], 8);
    assert_eq!(ledger.bombs, [1, 1, 1, 2]);
    ledger.record(&c, &row).unwrap();
    assert_eq!(ledger.pool[0], 12);
}

#[test]
fn zero_sum_alone_does_not_prove_correct_direction() {
    let mut book = Ledger::new(3);
    book.whists[1][0] = 17;
    let profile = Rules::preset("sochi");
    book.audit(&profile, &[-1020, 1020, 0]).unwrap();
    assert!(book.audit(&profile, &[1020, -1020, 0]).is_err());
}

#[test]
fn every_distribution_against_the_tariff_tables() {
    // Golden table by contract, in ordinary whole points, independent of Book.
    let mut cases = 0;
    for profile in crate::model::PROFILES {
        let c = table(profile, 3);
        let (stake, liability, consolation) = match profile {
            "sochi" => (1, 2, 0),
            "rostov" => (1, 1, 10),
            _ => (2, 2, -1),
        };
        for (level, price, quota) in [
            (6, 2, 4),
            (7, 4, 2),
            (8, 6, 1),
            (9, 8, 1),
            (10, 10, 1),
            (0, 10, 0),
        ] {
            for d in 0..=10 {
                for a in 0..=10 - d {
                    let b = 10 - d - a;
                    let misere = level == 0;
                    let mut row = play(&[d, a, b]);
                    row.level = level;
                    if misere {
                        row = passage(&[d, a, b], "misere");
                    }
                    let defended = !misere && (level != 10 || c.rules.whist_ten);
                    if !defended {
                        row.whist.clear();
                    }
                    let actual = one(profile, row);
                    let missed = i64::from(if misere { d } else { (level - d).max(0) });
                    assert_eq!(actual.pool, [if missed == 0 { price * 2 } else { 0 }, 0, 0]);
                    assert_eq!(actual.mountain[0], missed * price * 2 * stake);
                    for (seat, took) in [(1, a), (2, b)] {
                        let loss = if !defended || a + b >= quota {
                            0
                        } else if quota == 1 {
                            i64::from(seat == 2)
                        } else {
                            i64::from((quota / 2 - took).max(0))
                        };
                        let bonus = if consolation < 0 {
                            price * 2
                        } else {
                            consolation
                        };
                        let whists = if defended {
                            2 * (i64::from(took) * price * stake + bonus * missed)
                        } else if profile == "rostov" && !misere && level == 10 {
                            // Page 23: compensation goes to each opponent even without a whist.
                            2 * 10 * missed
                        } else {
                            0
                        };
                        assert_eq!(
                            actual.whists[seat],
                            [whists, 0, 0],
                            "{profile} {level} {d} {a} {b}"
                        );
                        assert_eq!(actual.mountain[seat], loss * price * liability);
                    }
                    actual.audit(&c.rules, &actual.balances(&c.rules)).unwrap();
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 1980);
}

#[test]
fn compare_mean_and_pairwise_methods_for_every_size_and_profile() {
    for profile in crate::model::PROFILES {
        for n in 2..=6 {
            let rules = Rules::preset(profile);
            for seed in 0..=200 {
                let mut book = Ledger::new(n);
                for i in 0..n {
                    book.pool[i] = ((i + seed) * 17 % 61) as i64;
                    book.mountain[i] = ((i * 3 + seed) * 19 % 37) as i64 - 18;
                    for j in 0..n {
                        if i != j {
                            book.whists[i][j] = ((i * 13 + j + seed) * 23 % 51) as i64;
                        }
                    }
                }
                book.audit(&rules, &book.balances(&rules)).unwrap();
            }
        }
    }
}

#[test]
fn book_page_21_three_active_players(){
    for dealer in [0,1,2]{
        let ctx=Context::arrange(Rules::preset("peter"),3,3,dealer,0);
        let mut l=Ledger::new(3);
        let r=ResultRow{whist:vec![1],returned:true,..play(&[5,3,2])};
        l.record(&ctx,&r).unwrap();
        assert_eq!([l.whists[1][0],l.whists[2][0]],[56,0]);
    }
}
#[test]
fn photo_totals(){
 let mut l=Ledger::new(3);
 l.pool=vec![6,8,4]; l.mountain=vec![10,22,26];
 l.whists=vec![vec![0,8,8],vec![8,0,0],vec![0,8,0]];
 for (name,expected) in [("sochi",[6080,-880,-5200]),("peter",[6080,320,-6400])]{
 let rules=Rules::preset(name);
 let b=l.balances(&rules);
 l.audit(&rules,&b).unwrap();
 assert_eq!(b,expected);
 }
}
#[test]
fn sitting_dealer_keeps_consolation(){
 let ctx=table("peter",4);
 let mut l=Ledger::new(4);
 let r=ResultRow{whist:vec![1],returned:true,..play(&[5,3,2,0])};
 l.record(&ctx,&r).unwrap();
 assert_eq!([l.whists[1][0],l.whists[2][0],l.whists[3][0]],[56,0,8]);
}

#[test]
fn club_terms_exclude_five_and_six_and_legacy_saves_keep_their_tariff(){
 for n in 4..=6{
    let ctx=table("gdansk",n);
    let mut t=vec![0;n]; t[0]=6;t[1]=2;t[2]=2;
    for r in [ResultRow{kitty:1,..play(&t)},ResultRow{kitty:-1,..play(&t)},ResultRow{shared:true,..passage(&t,"misere")}]{
        assert_eq!(Ledger::new(n).record(&ctx,&r).is_ok(),n==4);
    }
 }
 let mut ctx=table("rostov",3);
 ctx.rules.book_014=false;
 let mut ledger=Ledger::new(3);
 ledger.record(&ctx,&ResultRow{level:10,whist:vec![],..play(&[9,0,1])}).unwrap();
 assert!(ledger.whists.iter().flatten().all(|v|*v==0));
}

// A reversed transfer can still sum to zero. Build expected columns by seat,
// including inactive seats, without using Book, obligation or any tariff helper.
#[test]
fn rotating_contract_payees() {
    for profile in crate::model::PROFILES {
        let north = matches!(profile, "peter" | "nk" | "gdansk");
        for n in 2..=6 {
            for dealer in 0..n {
                let c = Context::arrange(Rules::preset(profile), n, n, dealer, 0);
                for pos in 0..c.active.len() {
                    let d = c.active[pos];
                    let w = c.active[(pos + 1) % c.active.len()];
                    for returned in [false, true] {
                        if returned && n == 2 { continue; }
                        for won in 0..=5 {
                            let mut tricks = vec![0; n];
                            tricks[d] = won;
                            tricks[w] = 10 - won;
                            let row = ResultRow {
                                declarer: d, whist: vec![w], returned, ..play(&tricks)
                            };
                            let mut ledger = Ledger::new(n);
                            ledger.record(&c, &row).unwrap();
                            let price = if north { 8 } else { 4 };
                            let debt = i64::from(6 - won);
                            let mut expected = Ledger::new(n);
                            expected.mountain[d] = price * debt;
                            let payment = price * i64::from(10 - won);
                            if north && !returned && n > 2 {
                                for &s in &c.active {
                                    if s != d { expected.whists[s][d] += payment / 2; }
                                }
                            } else {
                                expected.whists[w][d] += payment;
                            }
                            if profile != "sochi" {
                                let bonus = if north { 8 } else { 20 };
                                for &s in &c.active {
                                    if s != d {
                                        let to = if north && returned { w } else { s };
                                        expected.whists[to][d] += bonus * debt;
                                    }
                                }
                                if n >= 4 { expected.whists[dealer][d] += bonus * debt; }
                            }
                            assert_eq!(ledger, expected, "{profile} n={n}, d={d}, dealer={dealer}");
                            ledger.audit(&c.rules, &ledger.balances(&c.rules)).unwrap();
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn rostov_rejects_fourth_competing_hand() {
    let mut c = table("rostov", 4);
    c.rules.reveal_pass = true;
    let mut ledger = Ledger::new(4);
    let initial = ledger.clone();
    assert!(ledger.record(&c, &passage(&[1, 1, 7, 1], "pass")).is_err());
    assert_eq!(ledger, initial);
}
