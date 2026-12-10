# ADR 0078: Consolidate WT executables by runtime

- Status: Accepted
- Date: 2026-08-23

## Context

WT previously published many executable files for modes of the same release.
Separate files multiplied build, validation, image-contract, installation, and
upgrade bookkeeping without isolating those modes at runtime.

Three compatibility and audience boundaries are real. The user-facing client
must run without server or guest dependencies. The server links the supported
libvirt ABI. Guest tools must be static executables that work in golden images.

## Decision

Install three WT executables with distinct names:

| Executable | Runtime | Commands |
|------------|---------|----------|
| `wt` | user workstation | client and terminal workspace |
| `wts` | WT server | control daemon, API bridge, setup, and image management |
| `wtg` | WT guest | guest helpers including the Live observation relay |

`wts` is a GNU executable linked to the server's libvirt ABI. `wtg` is a
static musl executable baked into each guest image. `wt` remains the
user-facing client and does not acquire server or guest commands.

Long-running and internal entrypoints are explicit subcommands such as
`wts serve` and `wtg relay`. Command parsing dispatches into typed Rust library
code instead of spawning another WT executable.

Do not retain former executable names as compatibility shims. This is an
installation contract change deployed as one coherent server and guest image
generation. After upgrading, run `make nuke` and reinstall.

## Consequences

- The executable name states where it runs: client `wt`, server `wts`, or
  guest `wtg`.
- A normal server installation publishes `wts`; a guest image contains `wtg`.
- Updating `wts` or `wtg` requires validating all of its command modes.
