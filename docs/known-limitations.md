# Known limitations

## Nested KVM and image build resources

KVM E2E and golden-image builds need nested KVM, enough host CPU/RAM for an
8-vCPU nested guest, and free disk for image layers. See
[Development](../DEVELOPMENT.md) for the current host checks.

## Shell terminal compatibility

`wt shell` does not yet forward every terminal event (for example mouse drag /
motion, focus gained/lost, and guest window-title or bell propagation). See
[Terminal workspace](./guides/shell.md) for the tracked gaps.
