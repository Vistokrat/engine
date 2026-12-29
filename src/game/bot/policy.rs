use super::rollout::{cards, Model, Sample};
use super::*;

pub(super) fn decide<'a>(
    v: &'a Observation<'_>,
    model: Option<&Model>,
    level: u8,
    bid: Option<u8>,
) -> &'a Choice {
    if v.options.len() == 1 {
        return &v.options[0];
    }
    if level == 0 {
        return match v.phase {
            Phase::Play => v
                .options
                .iter()
                .filter(|a| a.card.is_some())
                .max_by_key(|a| {
                    if v.all_pass || v.misere {
                        7 - a.card.unwrap() % 8
                    } else {
                        a.card.unwrap() % 8
                    }
                }),
            Phase::Discard => v
                .options
                .iter()
                .filter(|a| a.card.is_some())
                .min_by_key(|a| {
                    if v.misere {
                        7 - a.card.unwrap() % 8
                    } else {
                        a.card.unwrap() % 8
                    }
                }),
            _ => None,
        }
        .unwrap_or_else(|| v.choose());
    }
    let Some(model) = model else {
        return v.choose();
    };
    let selected = match v.phase {
        Phase::Play => play_card(v, model, level),
        Phase::Bid | Phase::Order => offer(v, model, level, bid),
        Phase::Discard => discard(v, model, level, bid),
        _ => None,
    };
    selected.unwrap_or_else(|| v.choose())
}

fn play_card<'a>(v: &'a Observation<'_>, model: &Model, level: u8) -> Option<&'a Choice> {
    let samples: Vec<_> = model.samples(if level == 3 { 56 } else { 10 }).collect();
    if samples.is_empty() {
        return None;
    }
    let base = v.choose();
    v.options
        .iter()
        .filter(|a| a.card.is_some())
        .max_by_key(|a| {
            let c = a.card.unwrap();
            // Compare alternatives on the same deals, preferring the legacy
            // tie-break for exact ties to conserve high cards.
            let sum: i32 = samples.iter().map(|&s| model.evaluate(s, c, v.trump)).sum();
            (sum, a.id == base.id)
        })
}

fn strain(s: u8) -> Option<u8> {
    (s < NT).then_some(s)
}

fn trim(mut hand: u32, trump: Option<u8>, misere: bool) -> u32 {
    for _ in 0..2 {
        let candidate = cards(hand)
            .min_by_key(|c| {
                let suit = *c / 8;
                let rank = i32::from(*c % 8);
                if misere {
                    return -rank;
                }
                let n = (hand & (255 << (suit * 8))).count_ones();
                rank + if trump == Some(suit) {
                    14
                } else if n == 1 && rank < 6 {
                    -3
                } else {
                    0
                }
            })
            .expect("twelve cards before discard");
        hand &= !(1 << candidate);
    }
    hand
}

fn reward(tricks: i32, level: i32) -> i32 {
    if level == 0 {
        return if tricks == 0 { 10 } else { -10 * tricks };
    }
    let stake = (level - 5) * 2;
    if tricks >= level {
        stake
    } else {
        -(level - tricks) * stake * 2
    }
}

fn offer_step(choice: &Choice, bid: Option<u8>) -> Option<u8> {
    if choice.id == "hold" {
        return bid;
    }
    let (action, number) = choice.id.split_once(':')?;
    matches!(action, "bid" | "order").then(|| number.parse().ok())?
}

fn forecast_tricks(model: &Model, samples: &[Sample], step: u8, bidding: bool) -> Vec<i32> {
    let (target, suit) = auction::contract(step);
    let trump = strain(suit);
    let kitty = bidding && !(DARK_MISERE..TEN).contains(&step);
    samples
        .iter()
        .map(|&s| {
            let kept = if kitty {
                trim(model.hand | s.spare, trump, target == 0)
            } else {
                model.hand
            };
            model.predict(s, kept, trump, target == 0)
        })
        .collect()
}

fn offer<'a>(
    v: &'a Observation<'_>,
    model: &Model,
    level: u8,
    bid: Option<u8>,
) -> Option<&'a Choice> {
    let samples: Vec<_> = model.samples(if level == 3 { 32 } else { 10 }).collect();
    if samples.is_empty() {
        return None;
    }
    let bidding = v.phase == Phase::Bid;
    let mut forecast: [Option<Vec<i32>>; 12] = Default::default();
    let mut best = None;
    let mut score = i32::MIN;
    for choice in &v.options {
        let Some(step) = offer_step(choice, bid) else {
            continue;
        };
        let (target, suit) = auction::contract(step);
        if target == 0 && misere_risk(v.hand) > 30 {
            continue;
        }
        let kitty = bidding && !(DARK_MISERE..TEN).contains(&step);
        let key = usize::from(if target == 0 { 5 } else { suit }) + if kitty { 6 } else { 0 };
        let tricks =
            forecast[key].get_or_insert_with(|| forecast_tricks(model, &samples, step, bidding));
        let points: i32 = tricks.iter().map(|&n| reward(n, target)).sum();
        if points > score {
            score = points;
            best = Some(choice);
        }
    }
    if bidding && score < 0 {
        v.get("pass")
    } else if !bidding && score < -(samples.len() as i32) * 8 && v.get("escape").is_some() {
        v.get("escape")
    } else {
        best
    }
}

fn discard<'a>(
    v: &'a Observation<'_>,
    model: &Model,
    level: u8,
    bid: Option<u8>,
) -> Option<&'a Choice> {
    let samples: Vec<_> = model.samples(if level == 3 { 18 } else { 6 }).collect();
    if samples.is_empty() {
        return None;
    }
    let (floor, first) = auction::contract(bid?);
    let mut best = None;
    let mut utility = i32::MIN;
    let mut shapes = Vec::new();
    for a in cards(model.hand) {
        for b in cards(model.hand) {
            if (v.hand.len() == 12 && b <= a) || (v.hand.len() == 11 && b != a) {
                continue;
            }
            let kept = model.hand & !(1 << a) & !(1 << b);
            let remaining: Vec<_> = cards(kept).collect();
            for s in 0..=NT {
                if v.misere && s != NT {
                    continue;
                }
                let target = if v.misere {
                    0
                } else {
                    floor + i32::from(s < first)
                };
                if target > 10 {
                    continue;
                }
                let rank = if v.misere {
                    -misere_risk(&remaining)
                } else {
                    strength_of(&remaining, strain(s)) - 10 * target
                };
                shapes.push((rank, a, kept, s, target));
            }
        }
    }
    // Preserve ascending card and suit enumeration for ties across toolchains.
    shapes.sort_by_key(|item| std::cmp::Reverse(item.0));
    // Keep a shortlist for each possible trump, including raising the order
    // by one to return to a lower suit after a surprising kitty.
    let mut examined = [0; 5];
    for (_, card, kept, s, target) in shapes {
        let count = &mut examined[usize::from(s)];
        if *count >= if level == 3 { 6 } else { 2 } {
            continue;
        }
        *count += 1;
        let result: i32 = samples
            .iter()
            .map(|&sample| {
                let won = model.predict(sample, kept, strain(s), v.misere);
                reward(won, target) * 3 + if v.misere { -won } else { won }
            })
            .sum();
        if result > utility {
            utility = result;
            best = v.options.iter().find(|c| c.card == Some(card));
        }
    }
    best
}

pub(super) fn compare(
    v: &Observation<'_>,
    model: &Model,
    choice: &Choice,
    actual: &Choice,
    bid: Option<u8>,
) -> Option<String> {
    match v.phase {
        Phase::Play => {
            let (a, b) = (choice.card?, actual.card?);
            let (mut better, mut worse, mut same) = (0, 0, 0);
            for sample in model.samples(56) {
                match model
                    .evaluate(sample, a, v.trump)
                    .cmp(&model.evaluate(sample, b, v.trump))
                {
                    std::cmp::Ordering::Greater => better += 1,
                    std::cmp::Ordering::Less => worse += 1,
                    std::cmp::Ordering::Equal => same += 1,
                }
            }
            let n = better + worse + same;
            if n == 0 {
                return None;
            }
            if same == n {
                return Some(format!(
                    "Во всех {n} пробах {} и {} дали одинаковое число взяток.",
                    choice.label, actual.label
                ));
            }
            Some(format!(
                "По числу взяток ход {} вместо {} дал лучший результат в {better} из {n} проб. Хуже — в {worse}, без разницы — в {same}.",
                choice.label, actual.label
            ))
        }
        Phase::Order | Phase::Bid => {
            let samples: Vec<_> = model.samples(32).collect();
            if samples.is_empty() {
                return None;
            }
            let results = [choice, actual]
                .into_iter()
                .filter_map(|a| {
                    let step = offer_step(a, bid)?;
                    let target = auction::contract(step).0;
                    let wins = forecast_tricks(model, &samples, step, v.phase == Phase::Bid)
                        .into_iter()
                        .filter(|&n| if target == 0 { n == 0 } else { n >= target })
                        .count();
                    Some(format!(
                        "Заказ «{}» выполнен в {} из {} проб.",
                        a.label,
                        wins,
                        samples.len()
                    ))
                })
                .collect::<Vec<_>>();
            (!results.is_empty()).then(|| results.join(" "))
        }
        Phase::Discard => {
            let (a, b) = (choice.card?, actual.card?);
            let left = |c: Card| {
                v.hand
                    .iter()
                    .filter(|&&other| other != c && other / 8 == c / 8)
                    .count()
            };
            if a / 8 == b / 8 {
                Some(format!(
                    "Обе карты одной масти. При таком сносе у вас останется {}.",
                    actual.label
                ))
            } else {
                Some(format!(
                    "Остаток в масти после сноса {} — {}, после {} — {}.",
                    choice.label,
                    left(a),
                    actual.label,
                    left(b)
                ))
            }
        }
        _ => None,
    }
}

pub(super) fn reason(v: &Observation<'_>, choice: &Choice) -> String {
    let name = &choice.label;
    if v.options.len() == 1 {
        return format!("«{name}» — единственное доступное действие.");
    }
    match v.phase {
        Phase::Bid if choice.id == "look" => {
            "Откройте руку, чтобы оценить старшие карты и длину мастей перед заявкой.".into()
        }
        Phase::Bid if choice.id == "pass" => {
            "Возможный прикуп не гарантирует нужных взяток. Пас снижает риск недобора.".into()
        }
        Phase::Bid | Phase::Order if choice.id == "escape" => {
            "Оцените цену ухода без игры и риск недобрать больше взяток при розыгрыше.".into()
        }
        Phase::Bid | Phase::Order => {
            let aces = v.hand.iter().filter(|c| *c % 8 == 7).count();
            if name.contains("Мизер") {
                return "На мизере нужно отдать все взятки. Проверьте, где не хватает младших карт для выхода.".into();
            }
            let suit = choice
                .id
                .split_once(':')
                .and_then(|(_, step)| step.parse::<u8>().ok())
                .map(|b| auction::contract(b).1);
            let shape = if let Some(s) = suit.filter(|&s| s < NT) {
                format!(
                    "Возможных козырей — {}.",
                    v.hand.iter().filter(|c| *c / 8 == s).count()
                )
            } else {
                "Проверьте, чем будете брать взятки в каждой масти.".into()
            };
            format!(
                "Попробуйте «{name}». Тузов в руке — {aces}. {shape} Это оценка, а не гарантия."
            )
        }
        Phase::Discard => {
            let Some(card) = choice.card else {
                return String::new();
            };
            let length = v.hand.iter().filter(|c| *c / 8 == card / 8).count();
            if v.misere {
                format!("Снесите {name}. На мизере старайтесь сохранить младшие карты, чтобы уходить под ход.")
            } else if length == 1 {
                format!("После сноса {name} этой масти не останется. С козырем её можно будет перебить.")
            } else {
                format!("Попробуйте убрать {name}. Сравните, сколько старших карт и возможных козырей останется после сноса.")
            }
        }
        Phase::Play => {
            let Some(c) = choice.card else {
                return String::new();
            };
            if v.all_pass || v.misere && v.owner == v.declarer {
                return format!("Попробуйте {name}. Цель — брать как можно меньше. Сравните, какие старшие карты придётся оставить на конец.");
            }
            if v.misere {
                return format!(
                    "Попробуйте {name}, чтобы вынудить разыгрывающего взять хотя бы одну взятку."
                );
            }
            if let Some(lead) = v.lead {
                if let Some(top) = v
                    .table
                    .iter()
                    .max_by_key(|p| play::strength(p.card, lead, v.trump))
                {
                    if play::strength(c, lead, v.trump) > play::strength(top.card, lead, v.trump) {
                        return format!(
                            "{name} перебивает {}. Сравните, можно ли взять взятку дешевле.",
                            card_name(top.card)
                        );
                    }
                    if v.owner != v.declarer && top.seat != v.declarer {
                        return format!("Сейчас впереди партнёр. {name} оставляет ему взятку, если соперник не перебьёт.");
                    }
                    return format!("{name} не перебивает {}. Проверьте, на какую будущую взятку стоит приберечь старшую карту.",card_name(top.card));
                }
            }
            if v.trump == Some(c / 8) {
                format!("Ход {name} заставит соперников отдать козыри, если они у них есть.")
            } else {
                format!("Попробуйте выйти с {name}. В этой масти у вас {} карт. Сравните, у кого останется следующий ход.",v.hand.iter().filter(|x|*x/8==c/8).count())
            }
        }
        Phase::Whist | Phase::Half | Phase::Dealer => format!(
            "Сравните «{name}» с обязательством защиты. Всего от неё требуется взяток — {}.",
            v.required
        ),
        _ => format!("Сравните последствия действия «{name}» при тех же картах."),
    }
}
