# Server operations

WT servers run Ubuntu 24.04 amd64 with KVM. The `wt` account owns the WT
checkout and runs the server; it has no sudo rights. Install from an
administrator account with `sudo`; the installer drops to `wt` to build:

```text
cp examples/server-config/wt-server.development.toml ./server.toml
sudo scripts/install-server --config ./server.toml
```

`make install-server`, `make prepare-image`, `make clear`, and `make nuke`
call the same scripts through `sudo`.

The installer prepares libvirt, capacity state, pane observation, and a
verified guest golden image. Every image contains OpenSSH, QEMU guest support,
Byobu (with a recent tmux backend), and WT's guest helpers. Language toolchains
and other development packages are not baked in; install them inside a world
when needed.

Golden-image rebuilds refresh the minimal guest layer and WT binaries from the
pinned Ubuntu cloud image.

Installation requires a clean checkout: staged, unstaged, and untracked files
are all rejected before a production build starts. `wts --version`
prints the package version and full source commit SHA. The same identity is
recorded in guest-image provenance and logged when the server starts.

Runtime configuration is written to `/etc/wt/server.toml`. CPU, RAM, and disk
limits are materialized at `/etc/wt/capacity.toml`.

Request-initialization failures are recorded in the server journal. Inspect
them with `journalctl -u wts.service` when a client reports a context
refresh failure.

The server also exports `/home/wt/.ssh/authorized_keys` read-only to every
world. A systemd path unit republishes changes atomically, so adding or removing
a key on the KVM host updates SSH access to all running worlds without
recreating them. Other files under `/home/wt/.ssh` are never exposed.

Provisioning is not resumable. Remove a failed world and recreate it from the
golden image. A world disk cannot be smaller than the image build disk.

After upgrading WT, run `make nuke` and reinstall. There is no migration path
for prior installs, schemas, or generated configuration.

## Reset

`make clear` removes runtime state while preserving verified golden images.
`make nuke` removes the complete WT installation state, including worlds,
images, services, generated configuration, and registry. Neither command
removes source credentials or installed host packages and binaries.

Publishing a rebuilt golden image does not rewrite existing world overlays.
Each overlay still names its content-addressed backing-image generation, which
must remain present and intact for that world to continue working.
