# ADR 0079: Preserve Git protocol framing across optional gateway work

- Status: Superseded; the agent Git gateway and shared smart-protocol bridge are out of product scope and are being removed.
- Date: 2026-08-23

## Context

The agent Git gateway previously relayed `git-receive-pack` framing.

## Decision

This decision is withdrawn with gateway Git and `wt-git-smart-protocol`.
