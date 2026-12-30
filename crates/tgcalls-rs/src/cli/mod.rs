//! The command line: subcommands and flags. Parsed only in `main`.

use std::time::Duration;

use clap::{Args, Parser, Subcommand, ValueEnum};
use tgcalls_rs_app::lab::Trial;
use tgcalls_rs_app::network::Conditions;
use tgcalls_rs_app::{Parameters, Transport, Version};

#[cfg(test)]
mod tests;

/// Tries Telegram's call protocol on this device
#[derive(Debug, Parser)]
#[command(version)]
pub struct Cli {
    /// Log what happens to stderr
    #[arg(short, long, global = true)]
    pub verbose: bool,
    /// What to do.
    #[command(subcommand)]
    pub command: Command,
}

/// What to do.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// List the protocol versions, newest first
    Versions,
    /// Make a call between two peers on this device and report how it went
    Call(CallArgs),
    /// List the microphones and speakers
    #[cfg(feature = "devices")]
    Devices,
}

/// The call to make.
#[derive(Debug, Clone, Args)]
pub struct CallArgs {
    /// The protocol version, one of those that `versions` lists
    #[arg(long, value_name = "V", default_value_t)]
    pub protocol: Version,
    /// How long to talk
    #[arg(long, value_name = "N", default_value_t = 5, value_parser = clap::value_parser!(u32).range(1..=3600))]
    pub seconds: u32,
    /// How many media packets get lost
    #[arg(long, value_name = "PERCENT", default_value_t = 0.0, value_parser = percent)]
    pub loss: f64,
    /// How much later media packets arrive
    #[arg(long, value_name = "MS", default_value_t = 0, value_parser = clap::value_parser!(u32).range(0..=400))]
    pub delay: u32,
    /// How many signaling packets get lost
    #[arg(long, value_name = "PERCENT", default_value_t = 0.0, value_parser = percent)]
    pub signaling_loss: f64,
    /// Which packets get lost: the same ones for the same number
    #[arg(long, value_name = "N", default_value_t = 1)]
    pub seed: u64,
    /// Go through a relay, as calls do that hide the peers' addresses
    #[arg(long, value_name = "HOW", num_args = 0..=1, default_missing_value = "udp")]
    pub relay: Option<Relay>,
    /// What the server asks for, as in `phoneCall.custom_parameters`
    #[arg(long, value_name = "JSON", value_parser = parameters)]
    pub parameters: Option<Parameters>,
    /// Whose sound it is.
    #[cfg(feature = "devices")]
    #[command(flatten)]
    pub sound: SoundArgs,
}

/// Which devices take part in the call.
#[cfg(feature = "devices")]
#[derive(Debug, Clone, Args)]
pub struct SoundArgs {
    /// Hear yourself as the other side would: speak into the microphone, and listen to the
    /// speaker. Better with headphones
    #[arg(long)]
    pub devices: bool,
    /// Another microphone than the default one, by its id from `devices`
    #[arg(long, value_name = "ID", requires = "devices")]
    pub microphone: Option<String>,
    /// Another speaker than the default one, by its id from `devices`
    #[arg(long, value_name = "ID", requires = "devices")]
    pub speaker: Option<String>,
}

/// How a relay is reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Relay {
    /// By UDP
    Udp,
    /// By TCP
    Tcp,
}

impl From<&CallArgs> for Trial {
    fn from(args: &CallArgs) -> Self {
        Self {
            version: args.protocol,
            talk: Duration::from_secs(args.seconds.into()),
            conditions: Conditions {
                loss: args.loss / 100.0,
                delay: Duration::from_millis(args.delay.into()),
                seed: args.seed,
            },
            signaling_loss: args.signaling_loss / 100.0,
            relay: args.relay.map(|relay| match relay {
                Relay::Udp => Transport::Udp,
                Relay::Tcp => Transport::Tcp,
            }),
            parameters: args.parameters.unwrap_or_default(),
        }
    }
}

/// A call leaves out what it doesn't know. Here that would be a mistake without a word.
fn parameters(json: &str) -> Result<Parameters, String> {
    match Parameters::from_json(json) {
        parameters if parameters == Parameters::default() => {
            Err("nothing in it changes a call".into())
        }
        parameters => Ok(parameters),
    }
}

fn percent(text: &str) -> Result<f64, String> {
    let number = text.trim_end_matches('%').parse::<f64>();
    number
        .ok()
        .filter(|percent| (0.0..=100.0).contains(percent))
        .ok_or_else(|| "not a number from 0 to 100".into())
}
