# ADR 0077: Run one WT server daemon

- Status: Accepted
- Date: 2026-08-23

## Context

A WT server ran `wt-server` and a standalone pane-observation host process as
separate long-lived services. It also installed systemd path and oneshot units
to publish SSH authorized-key changes. The control plane and file watching still
had separate operational lifecycles.

These processes were installed, upgraded, restarted, diagnosed, and ordered as
one WT system. Their split added service dependencies and several places to look
for health and logs without providing an availability boundary: a usable WT
server required both persistent services.

## Decision

Run one persistent server service, `wts.service`. `wts` owns:

- the client control socket and guest lifecycle;
- the pane-observation vsock endpoint;
- watching and atomically publishing shared SSH authorized keys.

Remove the standalone host observation service and the path-triggered SSH-key
service pairs. The server starts each responsibility during startup, reports its
readiness as part of server readiness, and stops all of them during one orderly
shutdown. A failure that prevents a required responsibility from running fails
the server instead of leaving a partially available installation.

Keep internal components and task boundaries. Consolidating service ownership
does not require one event loop, shared mutable state, or unstructured error
handling. Blocking file and guest operations remain isolated from one another
by bounded worker tasks.

The combined service receives the credentials required by all of these
responsibilities. Credentials remain encrypted systemd credentials and are
opened only by the component that needs them. The server user and existing Unix
and vsock protocol authorization remain unchanged.

## Consequences

- Installation, upgrade, restart, health inspection, and logs have one server
  service boundary.
- Startup validates the required server runtime before reporting ready.
- A server restart also interrupts gateway and watcher work, and a fatal
  gateway or watcher failure restarts the control plane. The implementation
  must contain request failures and reserve process failure for a responsibility
  that cannot be restored safely.
- The server process has access to more capabilities and credentials than it
  did before. This is accepted because the former persistent WT services ran as
  the same `wt` identity and together formed one required trusted system.
