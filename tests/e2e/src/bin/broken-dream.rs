//! A dream binary that cannot start, for the supervisor upgrade tests
//! (F9-06): it says why on stderr and exits with status 3 before it
//! serves, so it fails the launcher's health check.

use std::process::ExitCode;

fn main() -> ExitCode {
    eprintln!("broken-dream: this build cannot start (a test fixture)");
    ExitCode::from(3)
}
