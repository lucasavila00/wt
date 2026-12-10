# ADR 0023: Bound snapshots and cover wtg tools JSON

- Status: Superseded for `wtg tools` coverage; snapshot line limits remain enforced by repository checks.
- Date: 2026-08-21

## Context

`wtg tools` JSON contracts previously drove large Insta snapshots.

## Decision

The `wtg tools` snapshot requirement is withdrawn with that surface. Committed
`.snap` files remain bounded by `wt-repository-checks` / `make check-snapshot-lines`.
