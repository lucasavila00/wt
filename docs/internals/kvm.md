# KVM

`wt-libvirt-kvm` owns machine creation, inspection, start, stop, disk usage,
and deletion. It creates qcow2 world overlays and libvirt domains and uses the
QEMU guest agent for bounded transport and readiness.

Every domain receives a deterministic MAC address derived from its provider
ID. The golden image contains a generic DHCP network configuration keyed by
that MAC. World creation does not attach a configuration seed or run an
operator recipe.

## Images

`wt-server-installer` builds one minimal guest image from the pinned Ubuntu
source inside a temporary KVM guest. The final image contains OpenSSH,
QEMU guest support, Byobu with a recent tmux backend, and WT's guest helpers.
Build-only packages and bootstrap state are removed before publication.

The image has a provenance manifest and checksum that cover the static WT guest
binaries. The provider rejects a world disk smaller than its template, then
creates a qcow2 overlay backed by the server's pinned image generation. Image
replacement affects only new worlds; old generations remain available to
existing world overlays. Because a world disk can be larger than the image
build disk, the guest's `wt-grow-root.service` grows the root partition and
filesystem to the end of the disk at every boot.

The image owns `wt:wt` at the host `wt` account's UID/GID, `/home/wt`, the shared Byobu
workspace profile, and the static `wtg` guest runtime. Provisioning validates
that foundation and applies only world-specific SSH and optional Git author
state.

Byobu is the only supported guest multiplexer wrapper; tmux is installed and
pinned as Byobu's backend. Language toolchains are not part of the golden
image. KVM E2E reuses the published local image after its first build in a
checkout.

## Readiness

Libvirt waits for the QEMU guest agent and an IPv4 address. The guest lifecycle
then creates SSH host keys, applies access state, proves the one-use login, and
removes the readiness key. Failed initial provisioning is not resumed; remove
the world and recreate it from the image.

Stopped worlds keep their disk and identity. Missing files, changed SSH
identity, or partial libvirt state fail closed.

## Full KVM E2E

Full KVM E2E requires a host with the full KVM and libvirt prerequisites. Every
run uses `make clear`, removes WT worlds and runtime state, installs the E2E
server from the current checkout into the ordinary host paths, and leaves that
marked test server installed. The Ubuntu source, verified golden image,
downloads, Cargo artifacts, and build caches remain available. Image preparation
rebuilds only when current provenance does not match.

The E2E host is a disposable environment with no production workload. Both
runtime cleanup and full server removal are safe there; the normal test path
uses the narrower cleanup so verified images and downloads can be reused.

Individual harnesses use temporary ports, databases, and disposable world
overlays for deterministic test state. Installation, image rebuild, reset, and
another E2E run cannot execute concurrently.
