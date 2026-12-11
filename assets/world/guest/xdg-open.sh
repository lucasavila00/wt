#!/bin/sh
# Worlds have no browser. Hand the target to the workstation instead: copy it
# to the clipboard with OSC 52, which Byobu's tmux and `wt shell` relay.
set -eu

if [ "$#" -ne 1 ]; then
    echo "usage: xdg-open URL|PATH" >&2
    exit 2
fi
target=$1

# A subshell: dash exits the whole script when a redirection on : fails.
if ! (: >/dev/tty) 2>/dev/null; then
    printf '%s\n' "$target"
    exit 0
fi

encoded=$(printf '%s' "$target" | base64 | tr -d '\n')
printf '\033]52;c;%s\007' "$encoded" >/dev/tty
if [ -n "${TMUX:-}" ]; then
    tmux display-message "Copied to your clipboard: $target" 2>/dev/null || true
fi
