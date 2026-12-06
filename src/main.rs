mod api;
mod ask;
mod config;
mod context;
mod dirs;
mod init;
mod key;
mod profile;
mod prompt;
mod redact;
mod render;
mod sse;
mod style;
mod tty;

use std::process::ExitCode;

use anyhow::{Result, bail};
use clap::{CommandFactory, Parser, Subcommand, ValueEnum};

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
    /// Ask how to do something and get the command explained
    Ask {
        /// The previous command line, for questions about it
        #[arg(long, value_name = "COMMAND")]
        last_command: Option<String>,

        /// The exit status of the previous command
        #[arg(long, value_name = "STATUS", allow_negative_numbers = true)]
        last_status: Option<i32>,

        /// Show the model and token usage under the answer
        #[arg(short, long)]
        verbose: bool,

        /// Draw on the terminal and print only the command (used by the fish binding)
        #[arg(long, hide = true)]
        hand_back: bool,

        /// The question, quoted or not
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        question: Vec<String>,
    },
    /// Print the shell integration: add `fishmate init fish | source` to config.fish
    Init {
        #[arg(value_enum)]
        shell: Shell,
    },
    /// Manage the Anthropic API key in the system keyring
    Key {
        #[command(subcommand)]
        action: KeyAction,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Shell {
    Fish,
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
        Err(err) if is_broken_pipe(&err) => ExitCode::FAILURE,
        Err(err) if err.is::<ask::Cancelled>() => ExitCode::from(130),
        Err(err) => {
            eprintln!("fishmate: {err:#}");
            ExitCode::FAILURE
        }
    }
}

/// Output piped into something like `head` that stopped reading: nothing to report.
fn is_broken_pipe(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|e| e.kind() == std::io::ErrorKind::BrokenPipe)
    })
}

fn run(cli: Cli) -> Result<()> {
    match cli.command {
        None if cli.context => print_context(),
        None => Ok(Cli::command().print_help()?),
        Some(Command::Ask {
            last_command,
            last_status,
            verbose,
            hand_back,
            question,
        }) => ask::run(ask::Args {
            question: question.join(" "),
            last_command,
            last_status,
            verbose,
            show_context: cli.context,
            hand_back,
        }),
        Some(Command::Init { .. }) if cli.context => {
            bail!("--context doesn't apply to init")
        }
        Some(Command::Init { shell: Shell::Fish }) => {
            print!("{}", init::fish(config::load()?.trigger));
            Ok(())
        }
        Some(Command::Key { .. }) if cli.context => {
            bail!("--context doesn't apply to key commands")
        }
        Some(Command::Key { action }) => match action {
            KeyAction::Set => key::set(),
            KeyAction::Remove => key::remove(),
        },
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
    println!(
        "\nThe fixed instructions go first. To see everything for one question: \
         fishmate --context ask <question>"
    );
    Ok(())
}
