use serde::{Deserialize, Serialize};

/// Wire revision of the online Sochi preset and its settlement semantics.
pub const ONLINE_RULES_VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Rules {
    pub profile: String, // sochi, peter, rostov, nk, gdansk
    pub target: i32,     // 1..100
    pub hard: bool,
    pub stalingrad: bool,
    // Preserve the serialized form (and event digest) of existing tables.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_dummy: bool,
    // Omit for legacy snapshots so their journal checksums remain stable.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub book_014: bool,
    pub whist_ten: bool,
    pub half: bool,
    pub gentle: bool,
    pub return_half: bool,
    pub second_responsible: bool,
    pub open_lead: bool,
    pub kitty_bonus: bool,
    pub reject_kitty: bool,
    pub escape: u8, // 0,2,3
    pub blind: bool,
    pub no_kitty_misere: bool,
    pub shared_misere: bool,
    pub repeat_pass: bool,
    pub progress: Vec<i32>,
    pub starts: Vec<i32>, // each nonempty, use last on overflow
    pub exit_on_loss: bool,
    pub reveal_pass: bool,
    pub dealer_zero: bool,
    pub zero: String, // mountain,pool,none
    pub penalties: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct ResultRow {
    pub kind: String,      // play, misere, pass
    pub level: i32,        // 6..10 or 0
    pub suit: u8,          // 0 spade,1 club,2 diamond,3 heart,4 NT
    pub declarer: usize,   // absolute seat, ignored on pass
    pub tricks: Vec<i32>,  // length n absolute seats
    pub whist: Vec<usize>, // absolute seats, in order
    pub finish: String,    // played, conceded (all pass against contract), half, escape, agreed
    pub kitty: i32,        // 0..3 fast tricks, -1 rejected
    pub multiplier: i32,   // 1 normal, 2/4 etc blind
    pub shared: bool,
    pub returned: bool,
    pub no_kitty: bool,
    pub dark_passers: Vec<usize>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Context {
    pub rules: Rules,
    pub n: usize,
    pub dealer: usize,
    pub active: Vec<usize>, // absolute seat IDs, first leads; 2 IDs for hussar, virtual third not in active
    pub stage: usize,
    pub humans: usize, // seats 0..humans human. hussar if n==2
}

pub const PROFILES: [&str; 5] = ["sochi", "peter", "rostov", "nk", "gdansk"];
impl Default for Rules {
    fn default() -> Self {
        Self::preset("sochi")
    }
}
impl Rules {
    pub fn preset(profile: &str) -> Self {
        let club = matches!(profile, "nk" | "gdansk");
        let peter = profile == "peter";
        let rostov = profile == "rostov";
        Self {
            profile: profile.into(),
            target: 20,
            hard: false,
            stalingrad: false,
            no_dummy: false,
            book_014: true,
            whist_ten: !matches!(profile, "rostov" | "nk"),
            half: profile != "sochi",
            gentle: peter || club,
            return_half: peter || club,
            second_responsible: true,
            open_lead: !club,
            kitty_bonus: !peter,
            reject_kitty: rostov || club,
            escape: if club { 3 } else { 0 },
            blind: false,
            no_kitty_misere: club,
            shared_misere: club,
            repeat_pass: false,
            progress: if peter || club {
                vec![2, 4, 6]
            } else {
                vec![1]
            },
            starts: if peter || club {
                vec![6, 7, 7]
            } else {
                vec![6]
            },
            exit_on_loss: club,
            reveal_pass: !rostov,
            dealer_zero: false,
            zero: if club { "pool" } else { "mountain" }.into(),
            penalties: false,
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        if !PROFILES.contains(&self.profile.as_str())
            || !(1..=100).contains(&self.target)
            || !matches!(self.escape, 0 | 2 | 3)
            || !matches!(self.zero.as_str(), "mountain" | "pool" | "none")
            || !(1..=12).contains(&self.progress.len())
            || !(1..=12).contains(&self.starts.len())
            || self.progress.iter().any(|v| !(1..=100).contains(v))
            || self.starts.iter().any(|v| !(6..=10).contains(v))
            || (self.profile == "rostov" && self.reveal_pass)
        {
            return Err("Недопустимые параметры конвенции".into());
        }
        Ok(())
    }
}
impl Context {
    pub fn four_player_terms(&self) -> bool {
        self.n == 4 || (!self.rules.book_014 && self.n > 4)
    }

    pub fn has_dummy(&self) -> bool {
        self.n == 2 && !self.rules.no_dummy
    }

    pub fn arrange(rules: Rules, n: usize, humans: usize, dealer: usize, stage: usize) -> Self {
        let active = (1..=n.min(3)).map(|k| (dealer + k) % n).collect();
        Self {
            rules,
            n,
            humans,
            dealer,
            active,
            stage,
        }
    }
    pub fn next_dealer(&self, pass: bool) -> usize {
        if pass && self.rules.repeat_pass {
            self.dealer
        } else if self.n >= 5 {
            (self.dealer + self.n - 1) % self.n
        } else {
            (self.dealer + 1) % self.n
        }
    }
}
