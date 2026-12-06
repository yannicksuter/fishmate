//! `fishmate ask`: one question, one streamed answer.

use std::fmt;
use std::io::{self, IsTerminal, Write};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use anyhow::{Result, anyhow};
use crossterm::event::{self, Event as Input, KeyCode, KeyEventKind, KeyModifiers};

use crate::api::{self, Event, Outcome, Request};
use crate::config;
use crate::context::Context;
use crate::render::{self, Frame, LineBuffer};
use crate::style::{Colors, Style};
use crate::tty::{self, RawMode};
use crate::{key, profile, prompt};

pub struct Args {
    pub question: String,
    pub last_command: Option<String>,
    pub last_status: Option<i32>,
    pub verbose: bool,
    /// Print the request instead of sending it.
    pub show_context: bool,
    /// Draw on the terminal and print only the command, for the fish binding.
    pub hand_back: bool,
}

/// Esc or Ctrl+C while the answer streams. main turns it into exit status 130
/// without a message; the fish binding then gives the question back.
#[derive(Debug)]
pub struct Cancelled {
    /// Whether anything of the answer made it to the screen.
    drawn: bool,
}

impl fmt::Display for Cancelled {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("cancelled")
    }
}

impl std::error::Error for Cancelled {}

pub fn run(args: Args) -> Result<()> {
    let config = config::load()?;
    // Accept the line as typed at the prompt, trigger character and all.
    let question = args
        .question
        .trim()
        .trim_start_matches(config.trigger)
        .trim();
    if question.is_empty() {
        return Err(anyhow!("the question is empty"));
    }
    let profile = profile::load();
    let context = Context::gather(args.last_command, args.last_status);
    let request = prompt::request(&config, &profile, &context, question);

    if args.show_context {
        print_request(&request);
        return Ok(());
    }

    let Some(key) = key::get()? else {
        return Err(anyhow!(
            "there's no API key yet. Store one with `fishmate key set`, or set ANTHROPIC_API_KEY."
        ));
    };

    let interactive = args.hand_back || io::stdout().is_terminal();
    let out: Box<dyn Write> = if interactive {
        Box::new(tty::writer()?)
    } else {
        Box::new(io::stdout())
    };
    let style = Style::new(Colors::detect(interactive), config.accent);
    let mut frame = Frame::new(out, style, render::frame_width());

    let answer = {
        let _raw = interactive.then(RawMode::enable).transpose()?;
        stream(
            api::Client::new(key),
            request,
            &mut frame,
            interactive,
            args.verbose,
        )
    };
    let answer = match answer {
        Err(err) if args.hand_back && err.downcast_ref::<Cancelled>().is_some_and(|c| !c.drawn) => {
            // Tells the binding the screen is as it was, so it can redraw the prompt in place.
            println!("untouched");
            return Err(err);
        }
        result => result?,
    };

    if args.hand_back
        && let Some(command) = answer.command
    {
        let cursor = render::first_placeholder(&command)
            .map(|at| format!(" {at}"))
            .unwrap_or_default();
        println!("edit{cursor}\n{command}");
    }
    Ok(())
}

struct Answer {
    command: Option<String>,
}

enum Msg {
    Text(String),
    Fallback { from: String, to: String },
    Done(Result<Outcome>),
}

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// Streams the answer into the frame. The request runs on its own thread so
/// this one can keep the spinner going and notice Esc or Ctrl+C.
fn stream(
    client: api::Client,
    request: Request,
    frame: &mut Frame<Box<dyn Write>>,
    interactive: bool,
    verbose: bool,
) -> Result<Answer> {
    let (tx, rx) = mpsc::channel();
    let done = tx.clone();
    thread::spawn(move || {
        let result = client.stream(&request, |event| {
            let msg = match event {
                Event::Text(text) => Msg::Text(text.to_string()),
                Event::Fallback { from, to } => Msg::Fallback { from, to },
            };
            tx.send(msg)
                .map_err(|_| anyhow!("nobody is listening anymore"))
        });
        let _ = done.send(Msg::Done(result));
    });

    let mut buffer = LineBuffer::default();
    let mut lines = Vec::new();
    let mut fallback = None;
    let mut tick = 0;
    let result = loop {
        if interactive && !frame.is_open() {
            let style = frame.style();
            let spinner = style.accent(SPINNER[tick % SPINNER.len()]);
            let label = style.dim("thinking · Esc to cancel");
            frame.status(&format!("{spinner} {label}"))?;
        }
        match rx.recv_timeout(Duration::from_millis(80)) {
            Ok(Msg::Text(text)) => {
                for line in buffer.push(&text) {
                    frame.line(&line)?;
                    lines.push(line);
                }
            }
            Ok(Msg::Fallback { from, to }) => fallback = Some((from, to)),
            Ok(Msg::Done(result)) => break result,
            Err(RecvTimeoutError::Timeout) => tick += 1,
            Err(RecvTimeoutError::Disconnected) => {
                break Err(anyhow!("the request stopped without an answer"));
            }
        }
        if interactive && cancel_pressed()? {
            let drawn = frame.is_open();
            if drawn {
                frame.note("Cancelled.")?;
            }
            frame.close(None)?;
            return Err(Cancelled { drawn }.into());
        }
    };
    if let Some(line) = buffer.finish() {
        frame.line(&line)?;
        lines.push(line);
    }

    let outcome = match result {
        Ok(outcome) => outcome,
        Err(err) => {
            frame.close(None)?;
            return Err(err);
        }
    };
    if let Some((from, to)) = fallback {
        frame.note(&format!("{from} declined this one, so {to} answered."))?;
    }
    let answered = lines.iter().any(|l| !l.trim().is_empty());
    match outcome.stop_reason.as_deref() {
        Some("max_tokens") => frame.note("The answer was cut off: it hit the length limit.")?,
        Some("refusal") => {
            let category = outcome
                .refusal_category
                .as_deref()
                .map(|c| format!(" (category: {c})"))
                .unwrap_or_default();
            frame.note(&format!("Claude declined to answer this{category}."))?;
        }
        _ if !answered => frame.note("The answer came back empty.")?,
        _ => {}
    }
    let footer = verbose.then(|| usage(&outcome));
    frame.close(footer.as_deref())?;

    let command = match outcome.stop_reason.as_deref() {
        Some("refusal") => None,
        reason => render::command(&lines, reason == Some("end_turn")),
    };
    Ok(Answer { command })
}

/// Reads whatever keys are waiting; true if one of them was Esc or Ctrl+C.
fn cancel_pressed() -> io::Result<bool> {
    while event::poll(Duration::ZERO)? {
        let Input::Key(key) = event::read()? else {
            continue;
        };
        if key.kind == KeyEventKind::Release {
            continue;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if key.code == KeyCode::Esc || (ctrl && matches!(key.code, KeyCode::Char('c' | 'd'))) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn usage(outcome: &Outcome) -> String {
    let usage = &outcome.usage;
    let input = usage.input + usage.cache_write + usage.cache_read;
    format!(
        "{} · {input} in, {} from cache · {} out",
        outcome.model, usage.cache_read, usage.output
    )
}

fn print_request(request: &Request) {
    println!(
        "To {} (effort {}), with your API key:\n",
        request.model,
        request.effort.as_str()
    );
    let count = request.system.len();
    for (i, block) in request.system.iter().enumerate() {
        println!("── system prompt, part {} of {count} ──\n", i + 1);
        println!("{}\n", block.trim_end());
    }
    for message in &request.messages {
        println!("── {} message ──\n", message.role);
        println!("{}", message.text.trim_end());
    }
}
