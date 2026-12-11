# ADR 0088: Grant local control access through the wt group

- Status: Accepted
- Date: 2026-12-10

## Context

A `bare_metal_local` context runs `wts api` on the server host, which connects
to the daemon's control socket at `/run/wt/server.sock`. The socket was `0600`
in a `0700` runtime directory, so only the `wt` account could use it. On a
desktop that hosts its own WT server, the person at the keyboard is a different
account, and the only way in was an OpenSSH hop to `wt@localhost`.

## Decision

The control socket is `0660` and `/run/wt` is `0750`, both group `wt`. Members
of the `wt` group may use a local context. Joining the group is an explicit
administrator action (`sudo usermod -aG wt $USER`) and grants the same control
over worlds that the `wt` account has; `wt` itself has no sudo rights
(ADR 0039).
Everyone else is still refused.

Remote clients are unchanged and keep using OpenSSH contexts.

## Consequences

- A desktop owner uses `kind = "bare_metal_local"` without running `sshd` or
  SSH-ing to themselves.
- `wt` group membership is the access boundary for local control, and
  administrators should treat it like membership in `libvirt`.
- A permission-denied error names the `wt` group as the fix.
