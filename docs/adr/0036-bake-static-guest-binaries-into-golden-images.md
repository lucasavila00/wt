# ADR 0036: Bake static guest binaries into golden images

- Status: Accepted; Date: 2026-08-22

## Problem

World provisioning used to copy immutable musl guest executables into every new
guest over QEMU guest-agent RPCs. That transfer was slow even though the files
were already built and every world started from a golden image. The executables
change with a WT release, not with an individual world.

## Decision

Build and validate the static guest runtime (`wtg`, including the Live
observation relay) before preparing the host image. Install binaries root-owned
with mode 0755, and verify their metadata and contents before publishing the
image.

World provisioning transfers only mutable, world-specific data such as SSH
access and optional Git identity. It invokes image-owned helpers and does not
replace executables.

A change to any static guest executable produces a new image generation.
Existing world overlays retain their original generation.

## Consequences

- New-world creation avoids serialized guest-agent write calls for immutable
  binaries.
- Release installation validates guest binaries once before image publication.
- Golden images are coupled to a WT source revision through the commit recorded
  in the manifest, as specified by ADR 0046.
- Old image generations must remain available while world overlays reference
  them.
