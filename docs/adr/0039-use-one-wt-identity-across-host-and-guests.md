# ADR 0039: Use one WT identity across host and guests

- Status: Accepted
- Date: 2026-08-22

## Context

Virtiofs passthrough preserves numeric ownership. Guest-created `0600` files
lose effective access when host and guest numeric IDs differ. WT therefore
needs one identity across that boundary for shared mounts such as SSH
authorized keys.

A fixed number does not work on shared machines: desktop packages already own
common IDs (on one development desktop GID `1001` belonged to 1Password), and
renumbering another product's group can break it.

## Decision

Every WT host and guest has user `wt`, primary group `wt`, and home
`/home/wt`. The numeric UID/GID are the host `wt` account's, whatever they are,
and guest images are built with the same numbers. This numeric identity is
part of the host/guest filesystem ABI of each server; no number is fixed in
advance.

`bootstrap-server-user` reuses an existing `wt` account that has primary group
`wt`, home `/home/wt`, shell `/bin/bash`, and a locked password. Otherwise it
creates one with the first free regular IDs `useradd` chooses. Regular IDs are
used because a fresh Ubuntu cloud image leaves them free, while its packages
claim system IDs. Bootstrap never renumbers or modifies another user or group.
Host WT services run as that account. The account has no sudo rights:
host installation and maintenance (`install-server`, `prepare-image`, `clear`,
`nuke`) run as root, started by an administrator with their own
password-protected `sudo`. They drop to `wt` with `runuser` for work `wt` must
own: building the checkout with `wt`'s rustup toolchain, publishing the SSH
authorized-keys share, and the image publication probe, which creates world
storage. Bootstrap removes the passwordless rule earlier versions installed.

The image build renders the host account's UID/GID into the guest recipe and
records them in the image manifest's `guest_identity`. `/home/wt` in the guest
is owned by those IDs. Virtiofs remains an unmapped passthrough mount. ACL
repair, supplementary-group access, and recursive ownership repair are not part
of the contract.

The libvirt worlds directory is deliberately outside the shared identity
contract. It remains owned by the `wt` UID and the host's numeric `kvm` group,
with mode `2770` and search access for `libvirt-qemu`. Server startup and every
domain creation validate that boundary. Tests must reject replacing its host
group and QEMU ACL with ordinary `wt:wt` ownership.

Enforce the contract at every boundary, always against the host `wt` account:

- bootstrap validates an existing account before creating or changing files;
- server installation validates that it runs as root, that `wt` owns the
  source checkout, and all managed paths;
- image publication validates the guest IDs and performs a host/guest mount
  probe with a `0600` file;
- server startup validates its effective IDs and every shared root;
- world creation validates the pinned image identity before creating a domain.

Each failure reports the expected and actual numeric IDs. An image built under
other IDs fails validation and must be rebuilt; there is no in-place UID
migration or compatibility mode.

## Rejected alternatives

- Passwordless `sudo` for `wt` (`NOPASSWD: ALL`): it is permanent root for the
  service account, and device-posture tools such as Kolide block hosts that
  have it.

- A fixed UID/GID such as `1001` or another "uncommon" number: it still
  collides with whatever a host already uses.
- Dynamic host IDs plus virtiofs ID mapping: adds a second mapping contract when
  building the image with the host's IDs keeps both sides identical.
- ACL or group repair: guest-created `0600` files can remove effective access.
