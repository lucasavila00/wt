# ADR 0082: Scope Codex sessions to worlds

- Status: Superseded; Codex session mounts were removed from WT.
- Date: 2026-08-27

## Context

WT previously mounted per-world Codex session directories into guests.

## Decision

This decision is withdrawn. WT no longer mounts Codex sessions or auth into
worlds. SSH authorized-keys sharing remains (ADR 0044). After upgrading, run
`make nuke` and reinstall.
