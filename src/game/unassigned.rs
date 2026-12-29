pub fn unassigned(tricks: &[i32]) -> i32 {
    let mut remaining: i32 = 10;
    for &count in tricks {
        remaining += 0 - count;
    }
    remaining
}
