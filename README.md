# fishmate

A shell coach for fish. You type a question at the prompt, starting with `#`,
and fishmate explains the command piece by piece before it puts it on your
command line. You read it, change it if you like, and run it yourself.

![Typing "# find the biggest files in my home folder" at a fish prompt. fishmate explains du -ah ~ | sort -rh | head -20 flag by flag, then puts the command on the prompt, where it gets changed to head -5 and run.](docs/demo.gif)

I wanted the explanation first and the command second. When I can see what
each flag does, I don't have to ask again next time. So every answer breaks
the command down, mentions a better tool when there is one (with the install
command if you don't have it yet), and warns you before anything that can
delete or overwrite data.

The answers come from Claude, so you need an Anthropic API key. Each question
is one request billed to it.

## Install

You need fish 4 and Rust 1.89 or newer.

```sh
cargo install --git https://github.com/yannicksuter/fishmate
```

Store your API key. It goes into your desktop's keyring (KDE Wallet or GNOME
Keyring), not into a file:

```sh
fishmate key set
```

If `ANTHROPIC_API_KEY` is set, fishmate uses that instead.

Then add this line to `~/.config/fish/config.fish` and open a new terminal:

```fish
fishmate init fish | source
```

## Use

Type a question starting with `#` and press Enter:

```
# find the biggest files in my home folder
# undo my last git commit but keep the changes
# why did that fail?
```

- The answer streams in under your question. Esc or Ctrl+C cancels and gives
  you the question back.
- The command lands on your prompt. If it needs something fishmate can't
  know, like a device name, it gets a placeholder such as `<device>` and the
  cursor sits on it.
- fishmate sees your previous command and its exit status, which is what makes
  "why did that fail?" work.
- Questions go into your history like any other line, so Up and Ctrl+R find
  them. Start the line with a space to keep one out.
- A line that doesn't start with `#` runs as usual.

You can also ask without the key binding: `fishmate ask how do I mount an iso`.

## What gets sent

Along with the question, each request carries the current directory, the
terminal name, your previous command and its exit status, and a short
description of your machine: OS, kernel, desktop, init system, root
filesystem, `$EDITOR`, your package managers, and which of a list of common
command-line tools are installed. Anything that looks like a secret (API
tokens, passwords, credentials in URLs) is replaced with `[redacted]` first.
It catches the common shapes and can miss others.

To see exactly what would go out, without sending anything:

```sh
fishmate --context ask how do I mount an iso
```

## Settings

`~/.config/fishmate/config.toml`, every line optional. These are the defaults:

```toml
model = "claude-opus-5-5"
effort = "medium"   # low, medium, high, xhigh or max
accent = "#a78bfa"  # color of the frame
trigger = "#"       # what a question starts with
```

After changing `trigger`, open a new terminal. `fishmate ask -v` shows the
model and token usage under the answer.

## Limitations

- fish only.
- It takes over the Enter key. If you have your own Enter binding, fishmate
  replaces it.
- I use it on CachyOS with KDE. Other Linux distributions should work; I
  haven't tried macOS.
- Answers can be wrong. That's one more reason the explanation comes first:
  read it before you run the command.

## License

MIT
