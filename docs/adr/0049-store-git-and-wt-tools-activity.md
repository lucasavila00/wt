# ADR 0049: Store Git and wtg tools activity

- Status: Superseded; Git/`wtg tools` activity ledgers are out of product scope and are being removed.
- Date: 2026-08-23

## Context

Gateway Git and `wtg tools` previously wrote activity rows into the registry.

## Decision

This decision is withdrawn. The multiplexer product does not keep provider
activity ledgers. After upgrading, run `make nuke` and reinstall; bootstrap
schema changes are not migrated.
