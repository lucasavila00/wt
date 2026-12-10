# ADR 0084: Give every world a parent mailbox

- Status: Superseded; parent mailboxes were removed. Controllers no longer use WT as an agent messaging bus.
- Date: 2026-09-03

## Context

Work in a world needed a durable path back to its controller that survived a
client disconnect and did not depend on live terminal observations.

## Decision

This decision is withdrawn. WT no longer provides parent mailboxes, mailbox
reads, or controller-oriented messaging tables. Worlds are KVM guests reached
through the human CLI, TUI, and SSH.
