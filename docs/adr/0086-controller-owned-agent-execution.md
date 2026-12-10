# ADR 0086: Controller-owned agent execution

- Status: Superseded; controller `exec_world` and bounded guest command transport for agent runtimes were removed.
- Date: 2026-09-05

## Context

Coupling agent sessions to WT made provider behavior, runtime upgrades, and
completion recovery part of world infrastructure.

## Decision

This decision is withdrawn. WT does not install, supervise, or transport
controller-owned agent runtimes. Worlds are KVM guests with recent tmux and the
`wt` multiplexer; operators use SSH and the TUI directly.
