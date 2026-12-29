pub fn scored_tricks(tricks: &[i32]) -> i32 {
    let mut total: i32 = 0;
    for &taken in tricks {
        total += taken;
    }
    total
}
