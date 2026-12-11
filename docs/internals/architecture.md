# Architecture

```text
wt client (CLI + shell TUI)
  └─ local process or OpenSSH ── wts API bridge
                                  └─ Unix socket (0600)
                                      └─ wts
                                          ├─ registry and capacity
                                          ├─ guest lifecycle
                                          ├─ pane observations (Live)
                                          └─ shared-file publication

wts ── wt-libvirt-kvm ── KVM + QEMU guest agent ── guest
                                                  └─ wtg + Byobu (tmux) + SSH
```

`wts` owns guests. The control plane has no TCP listener. Worlds reach the
same API on host vsock port 18018 through `wtg control`; `wts` identifies the
caller by vsock CID and scopes the request to the worlds that world created
(ADR 0089). Local and remote API
bridges send one versioned JSON request over stdio to the protected server
socket. The protocol carries world resources, a Git author for guest convenience,
server information, server-owned terminal-pane observations, and streamed
creation progress events.

## Crates

| Scope | Crates |
|-------|--------|
| WT | `wt-client`, `wt-control-protocol`, `wt-server`, `wt-guest`, `wt-observation`, `wt-server-installer` |
| Shared | `wt-libvirt-kvm`, `wt-workload-registry`, `wt-world` |
| Tests | `wt-end-to-end-tests` |

Installed WT executables are named by runtime: `wt` is the client, `wts` is
the server runtime, and `wtg` is the guest runtime. Crates retain narrower
internal ownership boundaries and do not each produce an installed program.

`wt-guest` owns guest lifecycle and the fixed guest identity. Its server-side
runtime calls image-installed helpers for SSH access, optional Git author
transfer, pane-observation relay install, and virtiofs SSH authorized-keys
mounts.

`wt-observation` owns Live pane observation: the guest relay polls Byobu panes
in the guest `wt-host` session, then sends each pane's screen fingerprint,
size, current working directory, and Byobu window index and name through its
authenticated server connection, with the raw viewport capture only for panes
whose screen the server does not already hold. `wts` replays new captures into
rendered terminal frames and keeps each world's complete latest snapshot only
in memory. No live pane observation is registry state.

## Shell playback

`wt shell` owns one SSH/PTY playback connection, reader thread, and `vt100`
parser for each currently SSH-openable world. Reader threads feed one bounded
event queue; the UI loop drains that queue and advances every parser whether a
world is visible or active. Inventory reconciliation can add or remove a world,
and reconnecting replaces its connection, parser, and stream identity.

Pane observations identify the world, tmux session, and pane. A world playback
connection renders the pane currently active in the shared tmux window; it
does not expose every pane in the world. The observation is server-owned and
does not change that shared selection.

The Live control activity renders each preview from the exact observed
pane frame. It does not use a world playback parser, so a different tab or a
second pane cannot appear in the wrong card. Live never resizes world
sessions: playback PTYs use the world view size in every mode and change only
when the shell's own terminal is resized. A frame larger than its card is
clipped to its bottom-left. Opening a preview verifies and selects the
observed pane through the existing SSH control master, then shows that
world's shared Byobu session.

The installer builds one minimal guest image: OS base, SSH, Byobu with a recent
tmux backend, and WT guest helpers. Worlds that need language toolchains install
them locally.

Provisioning is intentionally restart-only. WT does not resume an interrupted
sequence or repair partial guest state. Remove a failed world and create it
again from the guest image. After upgrading WT, run `make nuke` and reinstall;
there is no migration path for prior installs.

## State

- Client contexts: `~/.wt/config.toml`
- Managed SSH: `~/.ssh/wt/`
- Server configuration: `/etc/wt/server.toml`
- Capacity configuration: `/etc/wt/capacity.toml`
- Registry: `~/.local/state/wt/instances.db`
- World SSH public keys: `~/.local/state/wt/world-keys/`
- KVM machine files: the configured libvirt worlds directories

Each registry record is a guest with its resources, backend, disk, and SSH
endpoint.
