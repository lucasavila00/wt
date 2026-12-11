# ADR 0089: Let worlds manage their own worlds

- Status: Accepted
- Date: 2026-12-10

## Context

An agent working inside a world often needs a clean machine of its own: to hand
a sub-agent an isolated workspace, to test an install from scratch, or to run
something destructive. Until now only a workstation with a WT context could
create worlds, so the agent had to ask a person. Giving the guest a host
context would mean giving it SSH access to the server or the `wt` group, which
is control over every world.

## Decision

Every world can create and manage worlds through the host, and only the worlds
it created.

- `wts` serves the same control API on host vsock port 18018. It identifies the
  caller by vsock CID, the same way as pane observation, and runs the request as
  owner `world:<world-id>`. Requests on the Unix socket keep owner `wt`, which
  sees every world.
- The golden image ships a static `wt` at `/usr/local/bin/wt` and
  `~/.wt/config.toml` with one context, `host`, of kind `parent_world`. That
  context's API bridge is `wtg control`, which relays one request to host CID 2.
- `wts` generates an ed25519 key pair for each world at creation, keeps the
  public key in `~/.local/state/wt/world-keys/<world-id>.pub`, and installs the
  pair as `~/.ssh/wt_world_ed25519` in the world. A world created by another
  world authorizes the creator's public key in `~/.ssh/authorized_keys`, so the
  creator's `wt exec`, `wt cp` and `wt ssh` reach it directly on the libvirt
  network.
- Deleting a world first deletes every world it created, recursively.
- World names stay unique on the server. Worlds draw from the same capacity as
  the host's worlds; there is no separate quota.
- `wt ls` and `--json` show `created by <world>` for worlds another world
  created.

## Consequences

- An agent in a world can be told to run `wt help` and create its own
  sub-worlds without any credentials being copied in.
- A world can exhaust the server's shared capacity. Operators see these worlds
  in `wt ls` and can remove them, and removing the creator removes them all.
- Worlds created before this change have no world key and no `host` context;
  recreate them to use sub-worlds.
