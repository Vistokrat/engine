use std::{env, path::Path, process::ExitCode};

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    if !(1..=2).contains(&args.len()) {
        eprintln!("inspect <preferans.sqlite> [game-id]");
        return ExitCode::from(2);
    }
    match preferans_engine::inspect(Path::new(&args[0]), args.get(1).map(String::as_str)) {
        Ok(report) => {
            println!("{report}");
            ExitCode::SUCCESS
        }
        Err(reason) => {
            eprintln!("{reason}");
            ExitCode::FAILURE
        }
    }
}
