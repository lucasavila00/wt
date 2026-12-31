# Client and SSH

WT guests are persistent Ubuntu guests created from a server's verified golden
image. Each world has a persistent Byobu workspace and keeps its disk until it
is removed.

The client reads `~/.wt/config.toml`:

```toml
version = 1

[[contexts]]
name = "local"
kind = "bare_metal_local"

[[contexts]]
name = "lab"
kind = "bare_metal_ssh"
host = "wt-server"
```

A local context runs `wts api` on the workstation itself. Its control socket
accepts the `wt` user and members of the `wt` group, so add your account once
with `sudo usermod -aG wt $USER` and log in again. An SSH context runs
`wts api` through the named OpenSSH host. Use `CONTEXT.WORLD` explicitly; a short name works only when it
is unique across every context. World names cannot end in `-direct`, which is
reserved for managed SSH.

## Commands

| Command | Result |
|---------|--------|
| `wt new NAME` | Create a world, wait until it accepts SSH, and open its Byobu workspace |
| `wt ls` | List status, resources, and disk use |
| `wt start NAME` | Start the existing guest and disk |
| `wt stop NAME` | Shut down the guest and keep its disk |
| `wt exec NAME -- CMD...` | Run a command in the guest and exit with its status |
| `wt cp SRC... DEST` | Copy files between the workstation and one world |
| `wt ssh NAME` | Sync managed aliases and connect to Byobu |
| `wt code NAME` | Sync managed aliases and open the direct guest in VS Code |
| `wt shell` | Open all accessible worlds in one terminal workspace |
| `wt rm NAME` | Destroy the world |
| `wt rename NAME NEW_NAME` | Change a world's name without replacing its disk |
| `wt sync` | Rewrite managed SSH inventory |
| `wt diagnostics` | Compare the client build identity with every configured server |

`wt --version` prints the package version and full source commit SHA. A
`MISMATCH` in `wt diagnostics` means the client and that server came from
different commits, even when their control protocols remain compatible.
Use the compatible client binary reported by `wt diagnostics` when investigating
missing shell refreshes; a PATH-selected older client can mask otherwise healthy
server state.

Each world has an immutable UUID and a separately mutable, server-unique name.
The UUID names its writable qcow2 overlay on the server, so stopping, starting,
or renaming a world preserves its disk. A running disk display
such as `1.5G/32G` reports allocated and maximum size; a stopped world reports
allocated size only. `wt stop` keeps the overlay. `wt rm` deletes it and
destroys its libvirt domain and clears its pane observations.

New worlds require at least one valid regular `~/.ssh/*.pub` file. Private keys
are never sent to the server. Every world receives the workstation's global
Git `user.name` and `user.email`; creation stops before contacting the server
when either value is missing.

`wt new NAME` takes `--context`, `--vcpus`, `--memory MIB`, and `--disk GIB`;
`--context` is required when several contexts are configured. It never
prompts. It opens SSH only when standard input and output are terminals and
`--no-attach` and `--json` are absent. The interactive form lives in `wt shell`.

Provisioning is not resumable. Remove a failed world with `wt rm`, then create
its replacement from the golden image.

## Scripting and agents

Every command except `wt shell` runs without prompts. `wt ls --json` prints a
JSON array, and `wt new`, `wt start`, and `wt stop` accept `--json` to print
the resulting world. Each world object has `context`, `name`, `target`
(`CONTEXT.WORLD`), `world_id`, `status`, `vcpus`, `memory_mib`, `disk_gib`,
`disk_usage_bytes`, `guest_ip`, `last_error`, `ssh_alias` (the `-direct`
alias, or `null` without SSH access), and `created_by` (the world that created
it, or `null`).

`wt exec` runs one command in a running world. Arguments after `--` are passed
as an argument vector, quoted for the guest shell; use `bash -c` for pipelines.
Standard input is forwarded and output streams as it is produced. `-t`
allocates a terminal, `--cwd DIR` changes directory (`~/` is the guest home),
and `--env KEY=VALUE` exports a variable. `wt exec` exits with the command's
status, or `255` when WT or SSH fails before the command runs.

`wt cp` copies with `scp -p`, so file modes survive, and `-r` copies
directories. The world side is `[CONTEXT.]WORLD:PATH`; a colon before any slash
marks it, so prefix a local path that contains a colon with `./`. All sources
and the destination must cross between the workstation and one world. Use it to
bring your own credentials into a world:

```bash
wt new scratch --no-attach --json
wt cp ~/.config/gh/hosts.yml scratch:~/.config/gh/hosts.yml
wt exec scratch -- gh repo clone owner/repo
wt exec scratch --cwd repo -- make test
wt cp scratch:~/repo/report.xml ./
wt rm scratch
```

`exec` and `cp` resolve names like `start` and `stop`: `CONTEXT.WORLD` always
works and contacts only that context, while a short name must be unique across
every reachable context. They connect with the world's current host keys and
jump host directly, so they do not depend on the managed SSH inventory.

## From inside a world

Every world has `wt` preinstalled with one context, `host`
(`kind = "parent_world"`). It talks to the server that runs the world over
vsock, so it needs no credentials, and it sees and manages only the worlds this
world created. Removing a world also removes every world it created. On the
workstation, `wt ls` shows those worlds with `created by <world>`, and
`--json` has a matching `created_by` field.

```bash
# inside world "dev"
wt new sub --json
wt exec sub -- sh -c 'uname -a; nproc'
wt rm sub
```

Sub-worlds share the server's capacity and name space. `wt help` is written so
an agent can start from it alone.

## Panes and subagents

`wt pane` starts, watches, steers, waits for and stops programs in a world's
Byobu session, the same panes `wt shell` shows in Live. A pane is addressed as
`[CONTEXT.]WORLD:WINDOW`, where `WINDOW` is a window index, a window name, or
a pane ID such as `%3`. A name that matches several panes is an error that
lists their IDs.

| Command | Does |
|---|---|
| `wt pane ls [--json]` | Lists observed panes: `target`, `context`, `world`, `pane_id`, `window_index`, `window_name`, `cwd`, `rows`, `columns`. |
| `wt pane show TARGET [--json]` | Prints the current screen. JSON has `target`, `pane_id`, `cwd`, `rows`, `columns`, `cursor`, `fingerprint`, `lines` and `styled_lines`. `cursor` is the visible cursor cell as 0-based `{"row": ..., "column": ...}`, or `null` when the pane hides its cursor. `styled_lines` is `lines` grouped into runs of equal cell styling; a run is `{"text": ...}` plus any of `foreground`/`background` (`{"kind": "indexed", "index": N}` or `{"kind": "rgb", "red": …, "green": …, "blue": …}`; omitted when default), `bold`, `italic`, `underlined` and `inverse` that differ from the defaults. `fingerprint` changes when the text, the styling or the cursor changes. |
| `wt pane new WORLD [--name N] [--cwd DIR] [--json] -- CMD...` | Opens a window with the user's shell, types the command, and prints the `CONTEXT.WORLD:%ID` target. |
| `wt pane send TARGET [--key KEY]... [--enter] [--show] [TEXT\|-]` | Types text literally, then presses keys from an allow-list (`Enter`, `Escape`, `Tab`, arrows, `C-a`..`C-z`, `F1`..`F12`, ...). With `--show`, waits until the observed screen changes (up to 5s), then prints it. |
| `wt pane wait TARGET [--quiet S] [--until RE] [--timeout S] [--json]` | Returns when the screen is unchanged for `S` seconds or a line matches `RE`, printing it; exits 124 on timeout and 1 when the pane is gone. |
| `wt pane kill TARGET` | Closes the pane. |

`ls`, `show` and `wait` read the server's latest observation, so they need no
SSH. `new`, `send` and `kill` run the guest `wtg pane` helper over the world's
SSH. Observations lag the guest by up to one relay poll, so a plain `show`
right after a plain `send` can still print the pre-send screen; use
`send --show` when the next step depends on the send's effect, and `wait` to
let a program settle. From inside a world, the `host` context sees only the panes of worlds that
world created.

`wt skill` prints a skill that teaches an agent to coordinate subagents with
these commands, from starting a subagent in a pane to reading its history
through its own tools. Every world has it at
`/usr/local/share/wt/skills/wt-coordinator/SKILL.md`.

To give opencode in a world GitHub access without the easy ways of reading the
token, follow the [`wt-opencode-gh` skill](../../assets/skills/wt-opencode-gh/SKILL.md).

## Managed SSH

When `~/.ssh/config` does not exist, `wt sync` creates it with:

```sshconfig
Include ~/.ssh/wt/config
```

WT never modifies an existing main configuration. The include must be outside
any `Host` or `Match` block. WT owns `~/.ssh/wt/config` and
`~/.ssh/wt/known_hosts`, pins guest host keys, and uses a jump host for remote
contexts.

`CONTEXT.WORLD` opens the world's Byobu workspace (the only supported
multiplexer wrapper; tmux is Byobu's backend). `CONTEXT.WORLD-direct` opens a
normal guest shell or runs a command without attaching to Byobu. `wt code`
requires the local `code` CLI and VS Code Remote-SSH extension. Managed aliases
do not enable SSH-agent forwarding.

World-changing commands synchronize automatically. Run `wt sync` on another
workstation after changing worlds elsewhere.
