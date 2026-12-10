# ADR 0068: Reuse a host-local development-tools base image

- Status: Superseded; the development-tools image cache was removed. Golden images are minimal (OS + Byobu/tmux + SSH + WT guest helpers).
- Date: 2026-08-23

## Context

WT previously cached a fat development-tools image layer for warm golden-image
rebuilds.

## Decision

This decision is withdrawn. Golden images are minimal. Worlds that need
language toolchains install them locally. After upgrading, run `make nuke` and
reinstall; there is no cache migration.
