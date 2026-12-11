---
name: wt-coordinator
description: Coordinate coding subagents and other programs that run in Byobu panes of WT worlds. Use when you need to start, instruct, watch, unblock or collect work from them.
---

# Coordinating subagents with WT

A world is a KVM virtual machine with its own disk. Several programs can run
in one world, each in its own Byobu window, and share its disk (use a git
worktree per subagent when they edit the same repository). Create another
world only when the work needs its own machine. Inside a world, `wt` is
preinstalled with one context, `host`. There it manages only the worlds that
world created, and deleting a world deletes the worlds it created. From
inside a world, `wt pane` sees only the panes of worlds that world created,
not that world's own panes, so an empty `wt pane ls` inside does not mean
no agents are running in that world; those panes are seen from the
workstation or in the world's Byobu session.

## Two levels: workstation and world coordinators

When each world has its own coordinator agent in a pane (one per world or
project), coordination has two levels:

- The workstation coordinator talks to the person and to the coordinators
  inside the worlds. It relays goals and constraints (branch, tests,
  PR-only/no-merge, report back), keeps the visible record of what was
  asked and reported, and verifies results from outside the guest (for
  example the PR and its CI) before reporting them as done.
- Each in-world coordinator is autonomous inside its KVM world: it may
  dispatch subagents and use worktrees, branches and guest tools as the
  task requires. The workstation coordinator does not micromanage its
  steps or redo its work with workstation-side subagents; work that
  belongs to a world goes through that world's coordinator pane.

Run `wt help` and `wt help pane` for every option.

Your local shell expands an unquoted `~` before `wt` sees it. Give guest paths
relative to the guest home (`--cwd repo`), or quote them inside `sh -c '...'`.

The sections below are a reference, not a fixed order. `task-123` stands for
whichever world the program runs in.

## Start a subagent

```bash
wt exec task-123 -- gh repo clone owner/repo  # give it the code it needs
wt cp ./notes.md task-123:~/repo/notes.md     # and any input files
wt pane new task-123 --name agent --cwd repo -- opencode
```

`wt pane new` prints the pane's target, such as `host.task-123:%2`. Use that
target from then on: window names can repeat, pane IDs do not. The person
watching WT sees the pane live in `wt shell`.

## Give it the task

```bash
wt pane wait host.task-123:%2 --quiet 5       # let the program start
wt pane send host.task-123:%2 --enter "Fix issue #123 on a branch. When you finish or get stuck, write a short status to ~/status.md and stop."
```

Send each message as one line: a newline is typed as a key press and may
submit early. For long instructions, `wt cp` a file into the world and tell
the agent to read it. Tell a subagent where to write its results and
status, because the screen shows only what is visible right now; files and the
agent's own session history are the record.

## Send a message and read the reply

1. Send it and see its effect:
   `wt pane send TARGET --enter "your message" --show`.
   `--show` waits until the observed screen changes, then prints it. A plain
   `wt pane show` right after a plain `send` can still print the pre-send
   screen, because observations lag the guest by a relay poll or so; do not
   act on it or re-send on that basis.
2. Check it arrived: look for your text on the screen `--show` printed (or
   run `wt pane show TARGET` later, once the effect has had time to arrive).
3. Wait for the reply without blocking your session. Never run a
   foreground `wt pane wait` longer than ~30 seconds in your own session:
   you are the coordinator, and a blocked session cannot coordinate. For a
   long wait, run it as a background job/task/monitor/subagent, redirecting
   its output to a file, keep coordinating, and collect the printed screen
   when the wait finishes, e.g.:
   `wt pane wait TARGET --until 'TEXT' --timeout 1800 > wait.out 2>&1`
   in the background, then read `wait.out` (or `wt pane show TARGET`) on
   completion. Do not pipe a foreground wait through `tail`/`head`: it hides
   progress while waiting, and an interrupt loses the printed screen.
   Spinners, clocks and progress bars change the screen every second, so
   `--quiet` never fires while one is drawn; use it only for programs that
   stop drawing, and prefer `--until 'TEXT'` for idle text. A background
   wait exits 124 on timeout and 1 when the pane is gone.
4. Read the reply: `wt pane show TARGET`. Only the visible screen is there;
   anything that scrolled off is in the program's history on disk.

## Check on it

- `wt pane show TARGET` prints what it is doing now; `--json` adds a
  `fingerprint` that changes whenever the screen does, plus `cursor` and
  `styled_lines` (cell styling). Use `--json` to confirm a picker/menu
  highlight or cursor position before pressing Enter: a moved highlight
  changes neither the plain text nor, without styling, the fingerprint.
- `wt exec task-123 -- cat status.md` reads what it reported.
- History comes from the agent's own CLI, through `wt exec`. For example,
  opencode:

  ```bash
  wt exec task-123 --cwd repo -- sh -c '~/.opencode/bin/opencode session list'
  wt exec task-123 --cwd repo -- sh -c '~/.opencode/bin/opencode session export SESSION_ID'
  ```

  `session export` prints the full conversation as JSON.
  `opencode session list` shows only top-level sessions for the project
  directory it runs in, and opencode has no global all-sessions view:
  listing from another directory can return empty while live coordinator
  sessions exist in other projects in the same world. Sessions persist in
  the background service (check it with `opencode service status`) and on
  disk (`~/.local/share/opencode/opencode.db`) after their pane/TUI closes,
  for as long as the world disk lives; child/subagent sessions are reached
  through their parent coordinator session. To audit every session in a
  world, list from each project directory:

  ```bash
  wt exec task-123 -- sh -c 'for d in ~ ~/*/; do echo "== $d"; (cd "$d" && ~/.opencode/bin/opencode session list); done'
  ```

  After finding one, resume it from its own directory with
  `opencode --session <id>` or `opencode --continue`.
- `wt exec task-123 --cwd repo -- git log --oneline -5` and `gh pr view`
  show what it actually changed.

## Steer it

- Answer a question or redirect: `wt pane send TARGET --enter "Use the
  existing helper in src/util.rs instead."`
- Interrupt the current step: `wt pane send TARGET --key Escape`, or
  `--key C-c` to stop a running command.
- Long text from a file or pipe: `wt pane send TARGET - < message.txt`.
- Switch a live opencode pane that hit the free message limit to the
  workspace's OpenCode Go (paid) model. Importing the credential alone does
  not switch the TUI; it stays on the previously selected model:

  ```bash
  opencode auth export opencode > credentials.json   # workstation; holds secrets
  wt cp ./credentials.json task-123:~/credentials.json
  wt exec task-123 -- sh -c '~/.opencode/bin/opencode auth import ~/credentials.json'
  ```

  If that credential is not the active one, also run in the guest
  `opencode auth switch opencode <credential-id>` (the entry's `id` from the
  export). Then, pausing ~1-2s before each `wt pane show TARGET` (snapshots
  lag sends; the picker cursor may be invisible in captures):

  1. `wt pane send TARGET --enter "/models"`; wait for the picker.
  2. `wt pane send TARGET "<model-name>"` to filter by the OpenCode Go
     model's name, move to the OpenCode Go entry (not the free entry),
     `--key Enter`, `--key Enter` again for the effort step's `Default`.

  Verify the footer shows the OpenCode Go model. For future sessions, set
  the guest default in `~/.config/opencode/opencode.json` to
  `{"model": "<provider>/<model>"}` with that model's provider/model ID.

## Collect and clean up

```bash
wt cp task-123:~/repo/report.md ./reports/task-123.md
wt pane kill host.task-123:%2
```

When the work had a world of its own, `wt rm task-123` deletes it, its disk
and every world it created, so collect everything you need first.

## Rules

- Work that belongs to a world goes through that world's coordinator pane;
  give it the goal and constraints and let it work autonomously in the guest.
- Never block your session waiting: no foreground `wt pane wait` longer than
  ~30 seconds. Run long waits in a background task/monitor/subagent, keep
  coordinating, and collect the screen when they finish.
- Never paste secrets into a pane. Copy credential files with `wt cp` only when
  the task needs them.
- Check the result yourself (tests, diff, CI) before you report it as done.
