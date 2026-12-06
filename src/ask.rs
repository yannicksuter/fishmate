//! `fishmate ask`: one question, one streamed answer.

use std::io::{self, IsTerminal};

use anyhow::{Result, bail};

use crate::api::{self, Event, Outcome, Request};
use crate::config;
use crate::context::Context;
use crate::render::{self, Frame, LineBuffer, Spinner};
use crate::style::{Colors, Style};
use crate::{key, profile, prompt};

pub struct Args {
    pub question: String,
    pub last_command: Option<String>,
    pub last_status: Option<i32>,
    pub verbose: bool,
    /// Print the request instead of sending it.
    pub show_context: bool,
}

pub fn run(args: Args) -> Result<()> {
    let config = config::load()?;
    // Accept the line as typed at the prompt, trigger character and all.
    let question = args
        .question
        .trim()
        .trim_start_matches(config.trigger)
        .trim();
    if question.is_empty() {
        bail!("the question is empty");
    }
    let profile = profile::load();
    let context = Context::gather(args.last_command, args.last_status);
    let request = prompt::request(&config, &profile, &context, question);

    if args.show_context {
        print_request(&request);
        return Ok(());
    }

    let Some(key) = key::get()? else {
        bail!(
            "there's no API key yet. Store one with `fishmate key set`, or set ANTHROPIC_API_KEY."
        );
    };
    let client = api::Client::new(key);

    let tty = io::stdout().is_terminal();
    let style = Style::new(Colors::detect(tty), config.accent);
    let mut frame = Frame::new(io::stdout(), style, render::frame_width());

    let mut spinner = tty.then(|| Spinner::start(io::stdout(), style));
    let mut lines = LineBuffer::default();
    let mut fallback = None;
    let mut answered = false;
    let result = client.stream(&request, |event| {
        if let Some(mut spinner) = spinner.take() {
            spinner.stop();
        }
        match event {
            Event::Text(text) => {
                answered |= !text.trim().is_empty();
                for line in lines.push(text) {
                    frame.line(&line)?;
                }
            }
            Event::Fallback { from, to } => fallback = Some((from, to)),
        }
        Ok(())
    });
    drop(spinner);
    if let Some(line) = lines.finish() {
        frame.line(&line)?;
    }

    let outcome = match result {
        Ok(outcome) => outcome,
        Err(err) => {
            let _ = frame.close(None);
            return Err(err);
        }
    };
    if let Some((from, to)) = fallback {
        frame.note(&format!("{from} declined this one, so {to} answered."))?;
    }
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
    let footer = args.verbose.then(|| usage(&outcome));
    frame.close(footer.as_deref())?;
    Ok(())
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
