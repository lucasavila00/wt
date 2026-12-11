# ADR 0081: Observe terminal state from Byobu panes

- Status: Accepted
- Date: 2026-08-26
- Home: `crates/products/wt/observation` (`wt-observation`)

## Context

WT needs shared live previews of interactive Byobu panes for the multiplexer
Control UI without tracking an application's lifecycle. A world's playback PTY
shows only its selected Byobu pane, so it cannot supply independent previews of
every observed pane.

## Decision

The guest relay in `wt-observation` observes panes in the guest `wt-host`
session and reports them through its authenticated server connection. Each
observation identifies `(world, tmux session, pane ID)` and includes screen
fingerprint, size, current directory, and the Byobu window index and name. The
relay does only cheap work per tick: it lists panes, captures each viewport,
and hashes it. A report carries a pane's bounded raw capture only when the
server does not already hold that screen at that size. `wts` replays each new
capture into a `PaneRender` of styled terminal cells and reuses the stored
render for unchanged panes; a report that omits a capture the server lacks is
rejected, and the relay then resends every capture. Live shows no Git branch,
so the relay never runs Git.

`wts` keeps each world's complete latest snapshot only in bounded memory and
serves it with owner-scoped world metadata. No pane observation is registry
state. Server restart, world stop, or grant revocation clears the affected
observations. Per-world operation locks and run generations prevent in-flight
reports from restoring stale observations across a stop and restart.

Each Live preview renders its exact observed frame as inert cells. Opening it
verifies and selects that pane through the existing playback connection's SSH
control master, then shows the shared Byobu session. Collecting observations
does not switch panes or create playback connections.

Labels use the familiar Byobu window name, such as `Pane · window “shell”`,
with the window index available for ordering and disambiguation. Names and
indexes are presentation data; the exact pane target remains the identity.

Live shows each pane's latest frame under its plain identity
(`<context>.<world> · window “<name>”`) and infers nothing from pane timing:
observations carry no change time or freshness, a world card's status is the
world's registry status, and ordering is by world creation time, then window
index, with context errors last.

A missing observation means unavailable terminal data, not application exit.
No application lifecycle hook supplies live state.

## Consequences

- Multiple panes have independent previews, regardless of client playback.
- Window renames appear on the next report without changing pane identity.
- Observations disappear completely on server restart and return on new reports.
- WT depends on terminal semantics and represents uncertainty explicitly;
  Panes outside the guest `wt-host` Byobu session are not observed.
