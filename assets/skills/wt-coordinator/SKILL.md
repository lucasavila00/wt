---
name: wt-coordinator
description: Coordinate subagents and other terminal programs that run in WT worlds. Use when you need to start, instruct, watch, unblock or collect work from programs running in Byobu panes of WT virtual machines.
---

# Coordinating subagents with WT

A world is a KVM virtual machine with its own disk. Each subagent gets its own
world, so subagents cannot disturb each other or you. Inside a world, `wt` is
preinstalled with one context, `host`. There it manages only the worlds that
world created, and deleting a world deletes the worlds it created.

Run `wt help` and `wt help pane` for every option.

Your local shell expands an unquoted `~` before `wt` sees it. Give guest paths
relative to the guest home (`--cwd repo`), or quote them inside `sh -c '...'`.

## The workflow

1. One world per subagent: `wt new`, then give it code and inputs.
2. Start the program in a Byobu pane with `wt pane new`.
3. Send the task, including where to write results.
4. Wait for a state you can recognise.
5. Read the screen, the files it wrote, and its session history.
6. Steer it.
7. Collect results with `wt cp` and clean up.

Keep coordinating while subagents work: start every wait in the background,
and answer the person you work for in between.

## Byobu in a world

Each world runs one Byobu (tmux) session, `wt-host`. Its windows are the tabs
in the Byobu status bar; a window can be split into panes. `wt pane` works on
panes, addressed as `WORLD:WINDOW`, where `WINDOW` is a window index, a window
name or a pane ID such as `%3`.
- **Use pane IDs:** window names repeat, and indexes shift as windows close.
  Keep the `%ID` that `wt pane new` and `wt pane ls` print.
- **Shared with people:** the person you work for may be attached to the same
  session through `wt shell` or `wt ssh`, and sees your panes live. Open new
  windows with `wt pane new`, and don't type into panes you didn't start
  unless asked.
- **Programs outlive you:** a program keeps running in its pane when your
  command returns. `wt pane kill` stops it; when it exits on its own, the
  window keeps a shell.

## 1. Start a subagent

```bash
wt new task-123 --json                       # a few minutes; prints the world
wt exec task-123 -- gh repo clone owner/repo  # give it the code it needs
wt cp ./notes.md task-123:~/repo/notes.md     # and any input files
wt pane new task-123 --name agent --cwd repo -- opencode
```

`wt pane new` prints the pane's target, such as `host.task-123:%2`. Use that
target from then on: window names can repeat, pane IDs do not. The person
watching WT sees the pane live in `wt shell`.

## 2. Give it the task

```bash
wt pane wait host.task-123:%2 --quiet 5       # let the program start
wt pane send host.task-123:%2 --enter "Fix issue #123 on a branch. When you finish or get stuck, write a short status to ~/status.md and stop."
```

Send each message as one line: a newline is typed as a key press and may
submit early. For long instructions, `wt cp` a file into the world and tell
the agent to read it. Always tell a subagent where to write its results and
status. The screen shows only what is visible right now; files and the
agent's own session history are the record.

## 3. Wait without blocking

`wt pane wait` returns when a line matches `--until`, or when the screen has
not changed for `--quiet` seconds, then prints the screen. It exits 124 on
timeout and 1 when the pane is gone.

Pick the condition by what the program draws:

- **Programs that stop drawing when done** (a shell, a build, a test run):
  `--quiet` works.

  ```bash
  wt pane wait host.task-123:%2 --quiet 10 --timeout 1800
  ```

- **Programs that keep drawing** (spinners, clocks, progress bars, timers,
  most full-screen TUIs): the screen never goes quiet, so `--quiet` alone runs
  to the timeout. Wait for text instead:
  - A marker you asked for. Tell the program or agent to print a unique line
    when it finishes, such as `TASK-123 DONE`, then
    `wt pane wait TARGET --until '^TASK-123 DONE'`.
  - Text the screen shows only in the state you want. A shell prompt (`\$ $`),
    a result line, or a URL (`github\.com/.*/pull/[0-9]+`). Look at
    `wt pane show` once in that state, and pick text that appears nowhere else
    on the screen.
  - A file, when the result matters more than the screen. Poll
    `wt exec task-123 -- test -f status.md` from a background loop.

Add `--quiet` next to `--until` as a fallback for programs that do go still.
Always set `--timeout`. Run long waits from a background task or monitor, so
you can coordinate several agents at once.

## 4. Read the screen

`wt pane show TARGET` prints the visible screen, one line per row with
trailing spaces trimmed.
- **No history:** there is no scrollback. Full-screen programs redraw in
  place, and text that scrolled off is gone. Anything you need later belongs
  in a file or in the program's own history.
- **Layout:** read the whole screen before acting. Status bars, input lines and
  key hints usually sit at the bottom, and output in the middle. A line that
  looks like a question may be an example placeholder in an input box.
- **Changes:** `--json` prints `lines` and a `fingerprint` of the whole
  screen. A spinner changes the fingerprint every second, so to see whether
  anything meaningful happened, compare the lines you care about between two
  `show --json` calls, not the fingerprint.

## 5. Read history and results from disk

The screen is only the present. The record lives on the world's disk, and you
read it with `wt exec` and `wt cp`.
- **Files you asked for:** `wt exec task-123 -- cat status.md`.
- **Session history:** coding agents save every session on disk, usually under
  `~/.local/share/<agent>/`, `~/.local/state/<agent>/` or `~/.<agent>/`, and
  most can list and export sessions from their CLI. Find the history once with
  `wt exec task-123 -- sh -c 'ls ~/.local/share ~/.local/state'` and the
  agent's `--help`, then read sessions through its export command. Export
  commands print the full conversation, including tool calls, where the
  screen shows only its last page. For example, opencode has
  `opencode session list` and `opencode session export ID`.
- **The work itself:** `wt exec task-123 --cwd repo -- git log --oneline -5`,
  `git diff` and `gh pr view` show what actually changed. Trust these over
  what the agent says it did.

## 6. Steer it

- Answer a question or redirect: `wt pane send TARGET --enter "Use the
  existing helper in src/util.rs instead."`
- Interrupt the current step: `wt pane send TARGET --key Escape`, or
  `--key C-c` to stop a running command.
- Long text from a file or pipe: `wt pane send TARGET - < message.txt`.

## 7. Collect and clean up

```bash
wt cp task-123:~/repo/report.md ./reports/task-123.md
wt pane kill host.task-123:%2
wt rm task-123
```

`wt rm` deletes the world, its disk and every world it created. Collect
everything you need first.

## Rules

- One subagent per world. Worlds are cheap; shared state between agents is not.
- Never paste secrets into a pane. Copy credential files with `wt cp` only when
  the task needs them.
- Check the result yourself (tests, diff, CI) before you report it as done.
