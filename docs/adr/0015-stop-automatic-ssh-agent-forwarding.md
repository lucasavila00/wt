# ADR 0015: Stop automatic SSH-agent forwarding

- Status: Accepted
- Date: 2026-08-19

Managed world aliases do not enable SSH-agent forwarding. Guest code does not
receive the workstation agent by default. A user may explicitly opt into native
forwarding for one direct connection with
`ssh -A CONTEXT.WORLD-direct`; that bypass is outside WT's managed contract.
