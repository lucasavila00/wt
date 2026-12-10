# ADR 0087: Controller-owned agent messaging

- Status: Superseded; controller messaging and the remaining controller execution API were removed.
- Date: 2026-09-05

## Context

Controllers previously owned agent messaging while WT provided worlds and a
bounded command transport.

## Decision

This decision is withdrawn together with controller execution. WT has no parent
mailbox and no `exec_world` / `wt api` surface for controllers. Keep Live pane
observation as multiplexer UX; agent-tool gateway cleanup is tracked separately.
