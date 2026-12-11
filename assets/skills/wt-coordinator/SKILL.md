---
name: wt-coordinator
description: Coordinate coding subagents that run in WT worlds. Use when you need to start, instruct, watch, unblock or collect work from agents such as opencode running in their own WT virtual machines.
---

# Coordinating subagents with WT

A world is a KVM virtual machine with its own disk. Each subagent gets its own
world, so subagents cannot disturb each other or you. Inside a world, `wt` is
preinstalled with one context, `host`. There it manages only the worlds that
world created, and deleting a world deletes the worlds it created.

Run `wt help` and `wt help pane` for every option.

Your local shell expands an unquoted `~` before `wt` sees it. Give guest paths
relative to the guest home (`--cwd repo`), or quote them inside `sh -c '...'`.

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

```bash
wt pane wait host.task-123:%2 --quiet 60 --timeout 1800
wt pane wait host.task-123:%2 --until 'IDLE TEXT' --quiet 60 --timeout 1800
```

`wait` returns once a line matches `--until` or the screen has not changed for
`--quiet` seconds, then prints the screen. It exits 124 on timeout and 1 when
the pane is gone. A spinner or clock keeps the screen changing, so `--quiet`
alone can wait until the timeout. Look at `wt pane show` once while the
program is idle and use text only that state shows as `--until`. Run long
waits from a background task or monitor so you can coordinate several agents
at once.

## 4. Check on it

- `wt pane show TARGET` prints what it is doing now; `--json` adds a
  `fingerprint` that changes whenever the screen does.
- `wt exec task-123 -- cat status.md` reads what it reported.
- History comes from the agent's own tools, through `wt exec`. For opencode:

  ```bash
  wt exec task-123 --cwd repo -- sh -c '~/.opencode/bin/opencode session list'
  wt exec task-123 --cwd repo -- sh -c '~/.opencode/bin/opencode session export SESSION_ID'
  ```

  `session export` prints the full conversation as JSON.
- `wt exec task-123 --cwd repo -- git log --oneline -5` and `gh pr view`
  show what it actually changed.

## 5. Steer it

- Answer a question or redirect: `wt pane send TARGET --enter "Use the
  existing helper in src/util.rs instead."`
- Interrupt the current step: `wt pane send TARGET --key Escape`, or
  `--key C-c` to stop a running command.
- Long text from a file or pipe: `wt pane send TARGET - < message.txt`.

## 6. Collect and clean up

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
