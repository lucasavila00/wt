# ADR 0069: Use one development-tools golden image

- Status: Superseded; WT no longer ships a fat development-tools golden image. Worlds start from a minimal guest image.
- Date: 2026-08-23

## Context

WT previously baked language toolchains into every golden image.

## Decision

This decision is withdrawn with ADR 0068. Golden images are minimal (OS +
Byobu/tmux + SSH + WT guest helpers). After upgrading, run `make nuke` and
reinstall.
