# ADR 0016: Publish a standalone Git proxy

- Status: Superseded; standalone `wt-git-proxy` is out of product scope and is being removed.
- Date: 2026-08-19

## Context

A separate OpenSSH forced-command Git proxy existed for agent credentials
outside WT worlds.

## Decision

This decision is withdrawn. WT is a KVM world host and nested-tmux multiplexer.
Provider Git proxying is not part of that product. After upgrading, run
`make nuke` and reinstall; there is no migration path.
