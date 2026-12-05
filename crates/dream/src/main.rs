//! The `dream` binary: the Dream server entry point.

use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("--version" | "-V") => {
            println!("dream {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("dream: unknown argument '{other}'");
            ExitCode::from(2)
        }
        None => {
            eprintln!("usage: dream --version");
            ExitCode::from(2)
        }
    }
}
