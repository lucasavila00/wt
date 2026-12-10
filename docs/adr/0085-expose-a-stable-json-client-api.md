# ADR 0085: Expose a stable JSON client API

- Status: Superseded; the public `wt api` JSON contract was removed with controller `exec_world`.
- Date: 2026-09-03

## Context

Controllers needed a machine-readable world API independent of terminal UI text
and the internal client/server protocol.

## Decision

This decision is withdrawn. WT no longer ships `wt api`, `api/api.ts`, or
generated public JSON wire types for controllers. World lifecycle remains on the
human CLI (`wt new`/`ls`/`rm`/…) and the internal `wts` control protocol used by
that CLI and the shell TUI.
