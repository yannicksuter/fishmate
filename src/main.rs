mod config;
mod context;
mod dirs;
mod key;
mod profile;
mod redact;

use std::process::ExitCode;

use anyhow::{Result, bail};
use clap::{CommandFactory, Parser, Subcommand};

use crate::context::Context;

/// A shell coach for fish: ask how to do something, learn the command.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Print what would be sent to the API instead of sending it
    #[arg(long, global = true)]
    context: bool,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Manage the Anthropic API key in the system keyring
    Key {
        #[command(subcommand)]
        action: KeyAction,
    },
}

#[derive(Subcommand)]
enum KeyAction {
    /// Store the API key (hidden prompt, or one line from stdin)
    Set,
    /// Delete the stored API key
    Remove,
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("fishmate: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<()> {
    match (cli.command, cli.context) {
        (None, true) => print_context(),
        (None, false) => Ok(Cli::command().print_help()?),
        (Some(Command::Key { .. }), true) => bail!("--context doesn't apply to key commands"),
        (
            Some(Command::Key {
                action: KeyAction::Set,
            }),
            false,
        ) => key::set(),
        (
            Some(Command::Key {
                action: KeyAction::Remove,
            }),
            false,
        ) => key::remove(),
    }
}

fn print_context() -> Result<()> {
    let profile = profile::load();
    let context = Context::gather(None, None);
    println!(
        "Machine profile (cached in {}):\n",
        profile::cache_path().display()
    );
    print!("{}", profile.render());
    println!("\nThis request:\n");
    print!("{}", redact::redact(&context.render()));
    Ok(())
}
