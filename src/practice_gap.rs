pub fn saved_shortfall(target: i32, before: i32, after: i32) -> i32 {
    (if before < target { target - before } else { 0 })
        - (if after < target { target - after } else { 0 })
}
