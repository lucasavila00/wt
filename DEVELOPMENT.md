# Development

WT development requires Ubuntu 24.04 amd64, KVM, `sudo`, Git, OpenSSH client
and server, and stable Rust through rustup. Run setup as a normal user, never
as root.

## Install development dependencies

```bash
sudo apt-get update
sudo apt-get install -y shellcheck libvirt-dev
```

### KVM E2E host dependencies

The full KVM E2E suite needs the server's runtime and image-building tools in
addition to the development dependencies above. Install them on Ubuntu 24.04
with:

```bash
sudo apt-get update
sudo apt-get install -y \
    build-essential musl-tools pkg-config git curl cpu-checker \
    qemu-system-x86 qemu-utils libvirt-daemon-system libvirt-clients \
    virtiofsd virtinst libguestfs-tools ovmf libvirt-dev acl \
    openssh-client openssh-server
sudo usermod -aG libvirt,kvm "$USER"
```

`libvirt-dev` provides the native build dependency; `libvirt-clients` provides
`virsh`. Log out and back in after the group change, then verify that nested KVM
and the system libvirt connection are available:

```bash
test -r /dev/kvm && test -w /dev/kvm
virsh -c qemu:///system domcapabilities --virttype kvm >/dev/null
```

The E2E image builder creates an 8-vCPU, 8192-MiB nested guest. The outer host
must have at least 8 logical CPUs, 12 GiB RAM, and 20 GiB free on the workspace
filesystem. A WT world with 8 vCPUs, 16 GiB RAM, and a 64 GiB disk is the
recommended starting point. `make e2e-tests` checks these requirements before
compiling the installer.

## Prepare a fresh server

From an administrator account in a WT checkout:

```text
sudo scripts/bootstrap-server-user
```

Bootstrap reuses an existing `wt` account or creates `wt:wt` with the first
free regular UID/GID; guest images are built with the same numbers. It refuses
a mismatched existing account or `/home/wt` ownership and never changes other
users or groups. `wt` gets no sudo rights; bootstrap removes the passwordless
rule that earlier versions installed. As `wt` (`sudo -iu wt`), clone WT and
install stable Rust with rustup: the installer builds that checkout as `wt`.

## Install the server

Review the development install input, then install from an administrator
account. The installer runs as root and drops to `wt` to build and probe:

```bash
sudo /home/wt/wt/scripts/install-server --config /home/wt/wt/examples/server-config/wt-server.development.toml
```

`[observation].vsock_port` configures the Live pane-observation vsock endpoint.

## Install the client

```bash
scripts/install-client
mkdir -p ~/.wt
cp examples/client-config/wt.development.toml ~/.wt/config.toml
```

For the `local` context on the server itself, join the `wt` group once and
log in again: `sudo usermod -aG wt "$USER"`.

The client needs at least one regular public key in `~/.ssh/*.pub`. When the
main SSH configuration is absent, `wt sync` creates it with the managed
inventory include. It reports the required manual change instead of modifying
an existing file.

For the example remote `lab` context, add its server alias to `~/.ssh/config`:

```sshconfig
Host wt-server
    HostName SERVER_ADDRESS
    User wt
```

The server must allow TCP forwarding and reach its libvirt guest network. The
client does not need a direct route to guest addresses.

## Checks

```bash
cargo test --workspace
make static
```

The workspace test command skips the ignored real-system KVM test. Run it only
on a configured Ubuntu/KVM host:

```bash
make e2e-tests
```

## Manual world test

```bash
wt new WORLD --context local
wt ls
wt exec WORLD -- wtg help
ssh WORLD
wt rm WORLD
```

`wt new` opens the world Byobu workspace from a terminal. `wt exec` and the
`-direct` alias bypass the workspace shell.

## Reset

```bash
make clear
```

This destroys `wt-*` domains and removes worlds, the server database, generated
runtime configuration, and generated SSH inventory. It keeps verified golden
images, installed services, and downloaded image and package artifacts. Rerun
`sudo scripts/install-server --config PATH` afterward.

Use `make nuke` for a full teardown, including installed golden images,
services, and downloaded artifacts. After upgrading WT, prefer `make nuke` and
a fresh install; there is no migration path. Neither target uninstalls packages
and binaries.
