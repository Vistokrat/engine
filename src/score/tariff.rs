//! Arithmetic boundary shared by live play, manual records and replay.
//! Amounts use half-points, final balances use 1/120 whist.
//! Expressions are translated directly by tests/score_source.py.
use std::cmp::{max, min};

fn pick(condition: bool, yes: i64, no: i64) -> i64 {
    if condition {
        yes
    } else {
        no
    }
}

pub(crate) fn quota(level: i64) -> i64 {
    pick(level == 6, 4, pick(level == 7, 2, 1))
}

pub(crate) fn base(misere: bool, level: i64, factor: i64, bomb: i64) -> i64 {
    pick(misere, 10, 2 * (level - 5)) * 2 * factor * bomb
}

pub(crate) fn rate(north: bool, base: i64) -> i64 {
    pick(north, 2 * base, base)
}

pub(crate) fn shortfall(
    misere: bool,
    escaped: bool,
    conceded: bool,
    won: i64,
    escape: i64,
    deficit: i64,
) -> i64 {
    pick(
        misere,
        won,
        pick(escaped, escape, pick(conceded, 0, deficit)),
    )
}

pub(crate) fn share(amount: i64, units: i64, players: i64) -> i64 {
    amount * units / players
}

pub(crate) fn premium(low: i64, high: i64, suited: bool) -> i64 {
    pick(
        low == 7 && high == 7,
        3,
        pick(
            suited && low == 6 && high == 7,
            2,
            pick((suited && low == 5 && high == 6) || high == 7, 1, 0),
        ),
    )
}

pub(crate) fn kitty(rejected: bool, rostov: bool, fast: i64, factor: i64, rate: i64) -> i64 {
    pick(rejected, 20, pick(rostov, 20 * fast * factor, rate * fast))
}

pub(crate) fn sender(rejected: bool, owner: i64, declarer: i64) -> i64 {
    pick(rejected, declarer, owner)
}

pub(crate) fn receiver(
    returned: bool,
    north: bool,
    modern: bool,
    size: i64,
    seat: i64,
    dealer: i64,
    whister: i64,
) -> i64 {
    pick(
        returned && north && (seat != dealer || (modern && size < 4)),
        whister,
        seat,
    )
}

pub(crate) fn consolation(rostov: bool, factor: i64, rate: i64, missed: i64) -> i64 {
    pick(rostov, 20 * factor, rate) * missed
}

pub(crate) fn defense_loss(
    solo: bool,
    half: bool,
    second: bool,
    index: i64,
    quota: i64,
    taken: i64,
    rate: i64,
) -> i64 {
    pick(
        solo,
        (quota - taken) * pick(half, rate / 2, rate),
        pick(
            quota == 1 && second,
            pick(index == 1, pick(half, rate / 2, rate), 0),
            max(0, quota - 2 * taken) * pick(half, rate / 2, rate) / 2,
        ),
    )
}

pub(crate) fn pass_rate(price: i64, factor: i64) -> i64 {
    price * factor * 2
}

pub(crate) fn amnesty(tariff: i64, taken: i64, least: i64) -> i64 {
    tariff * (taken - least)
}

pub(crate) fn pass_credit(factor: i64, taken: i64, winners: i64) -> i64 {
    10 * factor * taken / winners
}

pub(crate) fn zero_pool(club: bool, rostov: bool, factor: i64, tariff: i64) -> i64 {
    pick(club, 4 * factor, pick(rostov, 2 * factor, tariff))
}

pub(crate) fn zero_discount(rostov: bool, north: bool, factor: i64, tariff: i64) -> i64 {
    pick(rostov, 2 * factor, pick(north, 2 * tariff, tariff))
}

pub(crate) fn portion(credit: i64, limit: i64, current: i64) -> i64 {
    min(credit, max(0, limit - current))
}

pub(crate) fn help(paid: i64) -> i64 {
    paid * 10
}

pub(crate) fn bomb(current: i64, factor: i64) -> i64 {
    min(8, current * factor)
}

pub(crate) fn stage(sochi: bool, current: i64, count: i64) -> i64 {
    pick(sochi && current >= 2, 0, min(current + 1, count - 1))
}

pub(crate) fn cost(north: bool, pool: i64, mountain: i64) -> i64 {
    (pick(north, 20, 10) * pool - 10 * mountain) * 60
}

pub(crate) fn balance(cost: i64, total: i64, seats: i64, pairs: i64) -> i64 {
    cost - total / seats + 60 * pairs
}

pub(crate) fn add(current: i64, delta: i64) -> i64 {
    current + delta
}

pub(crate) fn refused_club() -> i64 {
    4
}

pub(crate) fn after_contract(
    club: bool,
    peter: bool,
    defended: bool,
    on_loss: bool,
    missed: i64,
    level: i64,
    current: i64,
) -> i64 {
    pick(
        missed == 0 || on_loss,
        pick(
            club,
            pick(level == 7, 0, current),
            pick(
                peter,
                pick(
                    level >= 6 && level < 10 && (level < 8 || defended),
                    0,
                    current,
                ),
                0,
            ),
        ),
        current,
    )
}
