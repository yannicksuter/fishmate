# fishmate for fish: type "# how do I ..." and press Enter.
# Load it from config.fish with:  fishmate init fish | source

status is-interactive; or return

function __fishmate_enter --description 'Ask fishmate if the line is a question, otherwise run it'
    # In vi normal mode Enter also goes back to insert mode, as in fish's own vi bindings.
    if test "$fish_bind_mode" = default; and string match -qr -- 'vi|hybrid' "$fish_key_bindings"
        set -g fish_bind_mode insert
    end
    # With the completion pager open, Enter keeps doing what it always does.
    if commandline --paging-mode
        commandline -f execute
        return
    end
    set -l line (commandline | string collect)
    if not string match -qr -- '^\s*'@TRIGGER@'\s*\S' $line
        commandline -f execute
        return
    end

    # Like any command line, a question that starts with a space stays out of history.
    if not string match -q -- ' *' $line
        builtin history append -- $line
    end

    # The answer goes below the command line, the way fish's own __fish_echo
    # prints there. A grey autosuggestion is only drawn with the cursor at the
    # end; clear it so the question on screen is the one that was asked.
    if test (commandline --cursor) -eq (string length -- $line)
        printf '\e[J' >/dev/tty
    end
    set -l row (commandline --line)
    set -l below (math (count (commandline)) - $row + 1)
    string repeat -N \n --count=$below >/dev/tty

    set -l args ask --hand-back
    if set -q __fishmate_last_command
        set -a args --last-command=$__fishmate_last_command --last-status=$__fishmate_last_status
    end
    set -l answer (command fishmate $args -- $line)
    set -l code $status

    # fish redraws the prompt by moving up from where it thinks the cursor is.
    if test "$answer[1]" = untouched
        # Cancelled before anything was drawn: back up, redraw the prompt in place.
        printf '\e[%sA' $below >/dev/tty
    else
        # Newlines so the redraw lands below the answer, not on top of it.
        string repeat -N \n --count=(math (count (fish_prompt)) - 1) >/dev/tty
        string repeat -N \n --count=(math $row - 1) >/dev/tty
    end

    if test $code -ne 0
        # Cancelled or failed: give the question back, ready to try again.
        commandline -r -- $line
    else if set -q answer[2]
        commandline -r -- (string join \n -- $answer[2..])
        # "edit 12": put the cursor on the first <placeholder>.
        set -l cursor (string replace -rf -- '^edit (\d+)$' '$1' $answer[1])
        if test -n "$cursor"
            commandline --cursor $cursor
        end
    else
        commandline -r ''
    end
    commandline -f repaint
end

function __fishmate_postexec --on-event fish_postexec
    set -g __fishmate_last_status $status
    set -g __fishmate_last_command $argv[1]
end

# Both modes, whatever the key bindings are now: fish_vi_key_bindings and
# friends switch without an event, and the insert binding is unused in emacs mode.
bind -M default enter __fishmate_enter
bind -M insert enter __fishmate_enter
