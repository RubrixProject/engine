//! Says how fast a computer draws our scenes. For computers that are not ours, above all with old and integrated
//! graphics: one file without installation, which opens no window, uses no network, and writes one file with results.
//!
//! Whatever a driver does happens in a second process of this program, one for each scene. So the others go on, and the
//! file says what went wrong. How to read it: `docs/graphics-check.md`.

mod computer;
mod everything;
mod one;
mod options;
mod sizes;

use std::io::Write;
use std::process::ExitCode;

use options::{HELP, Job, Options};

#[cfg(feature = "licences")]
const LICENCES: &str = include_str!(env!("LICENCES"));
#[cfg(not(feature = "licences"))]
const LICENCES: &str = "Only the program that `dev graphics-check` builds has them.";

/// Exit code 0 if anything was measured, 1 if not, 2 for wrong arguments.
fn main() -> ExitCode {
    let options = match Options::read(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(why) => {
            eprintln!("{why}\n\n{HELP}");
            return ExitCode::from(2);
        }
    };
    match options.job {
        Job::Everything => everything::run(&options).unwrap_or_else(|why| {
            eprintln!("{why}");
            ExitCode::FAILURE
        }),
        Job::Cards | Job::One => one::run(&options),
        Job::Licences => {
            // It is long. Whoever looks at the first page only closes the output before the end.
            let _ = std::io::stdout().write_all(LICENCES.as_bytes());
            ExitCode::SUCCESS
        }
    }
}
