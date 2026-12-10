# Server operations

WT servers run Ubuntu 24.04 amd64 with KVM. Install as the normal `wt` user,
never as root.

```text
cp examples/server-config/wt-server.development.toml ./server.toml
scripts/install-server --config ./server.toml
```

The installer prepares libvirt, capacity state, the agent tool gateway, and a
verified guest golden image. Every image contains Git, OpenSSH, QEMU
guest support, Byobu, tmux, Diffo, WT's guest helpers, current Rust/Cargo,
Go, Python/uv, Node.js/nvm, build tools, CLI utilities including ShellCheck,
Docker with Compose.

Golden-image rebuilds reuse a verified local development-tools cache and refresh
WT's guest binaries instead of reinstalling language toolchains. Changing the
tool-layer policy invalidates the cache and fetches current upstream releases.

Controllers install and supervise their agent runtimes through `exec_world`.
Long-running installation jobs and services must use a guest process supervisor;
each execution request has a 60-second deadline.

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

Provider tokens and SSH private keys remain in encrypted systemd credentials.
The gateway identifies each guest from its vsock peer CID and active libvirt
domain; worlds receive no gateway or provider credentials. Gateway Git does
not pin provider SSH host keys, so provider key rotation cannot block worlds.

## Reset

`make clear` removes runtime state while preserving verified golden images.
`make nuke` removes the complete WT installation state, including worlds,
images, services, generated configuration, registry, and encrypted
credentials. Neither command removes source credentials or installed host
packages and binaries.

Publishing a rebuilt golden image does not rewrite existing world overlays.
Each overlay still names its content-addressed backing-image generation, which
must remain present and intact for that world to continue working.
