# ADR 0077: Run one WT server daemon

- Status: Accepted
- Date: 2026-08-23

## Context

A WT server previously split long-lived responsibilities across multiple
systemd units. Those processes were installed, upgraded, restarted, diagnosed,
and ordered as one WT system. The split added service dependencies without an
availability boundary: a usable WT server required the whole set.

## Decision

Run one persistent server service, `wts.service`. `wts` owns:

- the client control socket and guest lifecycle;
- in-process Live pane observation intake from the guest relay;
- watching and atomically publishing shared SSH authorized keys.

Remove any standalone host observation service and path-triggered SSH-key
service pairs. The server starts each responsibility during startup, reports its
readiness as part of server readiness, and stops all of them during one orderly
shutdown. A failure that prevents a required responsibility from running fails
the server instead of leaving a partially available installation.

Keep internal components and task boundaries. Consolidating service ownership
does not require one event loop, shared mutable state, or unstructured error
handling.

## Consequences

- Installation, upgrade, restart, health inspection, and logs have one server
  service boundary.
- Startup validates the required server runtime before reporting ready.
- After upgrading WT, run `make nuke` and reinstall; there is no migration path
  for prior multi-unit installs.
