# ADR 0018: Own the guest foundation in the golden image

- Status: Accepted
- Date: 2026-08-20

The golden image owns the guest foundation:

- `wt:wt` with home `/home/wt`, at the host `wt` account's UID/GID (ADR 0039);
- the shared Byobu workspace profile (tmux is Byobu's backend only);
- the WT access, optional Git author, Live observation relay, and shared-file
  mount helpers;
- a strict image-build result marker recording the identity contract.

`wt-guest` validates this foundation and applies per-world SSH keys, optional
Git author state, and observation vsock access. It does not create or repair a
missing image contract. Provisioning has no checkpoints; remove a failed world
and create a fresh disk.

The reusable image contains no reusable SSH host keys. Provisioning generates
per-world keys and proves the one-use readiness login before removing it.
Replacing the golden image affects only newly created worlds. After upgrading
WT, run `make nuke` and reinstall; there is no migration path.
