# ADR 0020: Share scoped agent credentials and history

- Status: Superseded; Codex auth and session mounts were removed. SSH authorized-keys sharing remains (ADR 0044).
- Date: 2026-08-21

## Context

WT previously exported Codex authentication and per-world session directories
into guests over virtiofs.

## Decision

This decision is withdrawn. WT does not share Codex credentials or history with
worlds. Shared SSH authorized keys remain under ADR 0044. After upgrading, run
`make nuke` and reinstall.
