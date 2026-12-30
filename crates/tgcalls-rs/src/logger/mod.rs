//! Logging to stderr, installed once by `main`.

use tracing_subscriber::filter::LevelFilter;

/// Starts logging: what goes wrong, or with `verbose` what happens.
pub fn init(verbose: bool) {
    let level = if verbose {
        LevelFilter::DEBUG
    } else {
        LevelFilter::ERROR
    };
    tracing_subscriber::fmt()
        .with_max_level(level)
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();
}
