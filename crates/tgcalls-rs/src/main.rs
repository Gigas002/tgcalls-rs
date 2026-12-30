//! `tgcalls-rs`: tries Telegram's call protocol on this device. Parses the command line, starts
//! logging, runs the command on stdout and turns the outcome into an exit code; everything
//! else is in modules.

mod cli;
mod commands;
mod error;
mod logger;

use std::process::ExitCode;

use clap::Parser;

fn main() -> ExitCode {
    let cli = cli::Cli::parse();
    logger::init(cli.verbose);
    match commands::run(&cli.command, &mut std::io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
