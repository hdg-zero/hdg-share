use std::process::ExitCode;

use clap::Parser;
use hdg_share::cli::Cli;

fn main() -> ExitCode {
    Cli::parse().run().unwrap_or_else(|error| {
        eprintln!("hdg-share : {error:#}");
        ExitCode::FAILURE
    })
}
