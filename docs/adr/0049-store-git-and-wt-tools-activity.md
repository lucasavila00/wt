# ADR 0049: Store Git and wtg tools activity

- Status: Superseded; remove shell activity ledger UI, `wt reports` /
  `ClearReports`, and `agent_tool_reports`. Existing databases are
  nuke-after-upgrade with no migration.
- Date: 2026-08-23

## Decision

This decision is withdrawn. WT no longer surfaces Git / wt-tools action history
on world cards, and it no longer stores or lists `agent_tool_reports`. Clear
server state after upgrade; do not migrate leftover activity or report rows.
