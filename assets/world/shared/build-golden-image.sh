#!/bin/sh
set -eu

shutdown() {
    status=$?
    trap - EXIT
    sync
    systemctl poweroff || true
    exit "$status"
}
trap shutdown EXIT

. /var/tmp/wt-image-build.env

phase() {
    echo "WT_IMAGE_PHASE=$*" > /dev/ttyS0
}

phase "installing base packages"
/bin/sh /var/tmp/wt-install-packages.sh \
    openssh-server qemu-guest-agent ca-certificates cloud-guest-utils git curl

phase "configuring guest identity and services"
systemctl enable --now qemu-guest-agent.service
systemctl disable --now ssh.service ssh.socket
if ! getent group "$WT_GROUP" >/dev/null; then
    groupadd --gid "$WT_GID" "$WT_GROUP"
fi
if ! id "$WT_USER" >/dev/null 2>&1; then
    useradd --uid "$WT_UID" --gid "$WT_GROUP" --create-home \
        --home-dir "$WT_HOME" --shell /bin/bash "$WT_USER"
fi
test "$(id -u "$WT_USER")" = "$WT_UID"
test "$(id -g "$WT_USER")" = "$WT_GID"
test "$(getent passwd "$WT_USER" | cut -d: -f6)" = "$WT_HOME"

phase "installing terminal build dependencies"
/bin/sh /var/tmp/wt-install-packages.sh \
    build-essential pkg-config bison libevent-dev libncurses-dev

phase "installing Byobu and its tmux backend"
/bin/sh /var/tmp/wt-install-terminal.sh

install -d -m 0755 /usr/local/share /usr/local/libexec
printf "WT_USER='%s'\nWT_GROUP='%s'\nWT_UID='%s'\nWT_GID='%s'\nWT_HOME='%s'\n" \
    "$WT_USER" "$WT_GROUP" "$WT_UID" "$WT_GID" "$WT_HOME" \
    > /usr/local/share/wt-guest-contract
chmod 0644 /usr/local/share/wt-guest-contract
install -m 0644 /var/tmp/wt-tmux.conf /usr/local/share/wt-tmux.conf
install -m 0755 /var/tmp/wt-guest-access /usr/local/libexec/wt-guest-access
install -m 0755 /var/tmp/wt-guest-git-author \
    /usr/local/libexec/wt-guest-git-author
install -m 0755 /var/tmp/wt-guest-observation-relay /usr/local/libexec/wt-guest-observation-relay
install -m 0755 /var/tmp/wt-guest-mount-shared-files \
    /usr/local/libexec/wt-guest-mount-shared-files
install -m 0755 /var/tmp/wt-grow-root /usr/local/libexec/wt-grow-root
install -m 0644 /var/tmp/wt-grow-root.service /etc/systemd/system/wt-grow-root.service
systemctl enable wt-grow-root.service
printf '%s  %s\n' "$TMUX_CONFIG_SHA256" \
    /usr/local/share/wt-tmux.conf | sha256sum --check --strict
printf '%s  %s\n' "$ACCESS_SHA256" \
    /usr/local/libexec/wt-guest-access | sha256sum --check --strict
printf '%s  %s\n' "$GIT_AUTHOR_SHA256" \
    /usr/local/libexec/wt-guest-git-author | sha256sum --check --strict
printf '%s  %s\n' "$OBSERVATION_RELAY_SHA256" \
    /usr/local/libexec/wt-guest-observation-relay | sha256sum --check --strict
printf '%s  %s\n' "$MOUNT_SHARED_FILES_SHA256" \
    /usr/local/libexec/wt-guest-mount-shared-files | sha256sum --check --strict
printf '%s  %s\n' "$GROW_ROOT_SHA256" \
    /usr/local/libexec/wt-grow-root | sha256sum --check --strict
printf '%s  %s\n' "$GROW_ROOT_SERVICE_SHA256" \
    /etc/systemd/system/wt-grow-root.service | sha256sum --check --strict

phase "installing guest tools"
/bin/sh /var/tmp/wt-guest-image-build.sh

phase "validating installed Byobu terminal stack"
test "$(/usr/bin/tmux -V)" = "tmux $TMUX_VERSION"
test "$(dpkg-query -W -f='${Version}' byobu)" = "$BYOBU_VERSION"
test -x /usr/bin/byobu-tmux
printf '%s  %s\n' "$GHOSTTY_TERMINFO_SHA256" \
    /usr/share/terminfo/g/ghostty | sha256sum --check --strict
cmp /usr/share/terminfo/g/ghostty /usr/share/terminfo/x/xterm-ghostty
TERM=ghostty tput colors >/dev/null
TERM=xterm-ghostty tput colors >/dev/null
DEBIAN_FRONTEND=noninteractive apt-get autoremove --purge -y \
    build-essential pkg-config bison libevent-dev libncurses-dev
DEBIAN_FRONTEND=noninteractive apt-get purge -y \
    cloud-init cloud-initramfs-copymods cloud-initramfs-dyn-netconf
DEBIAN_FRONTEND=noninteractive apt-get autoremove --purge -y
apt-get clean
command -v cloud-init && exit 1

rm -f /var/tmp/wt-*.sh /var/tmp/wt-image-build.env \
    /var/tmp/wt-tmux.conf /var/tmp/wt-byobu-color /var/tmp/wt-guest-* \
    /var/tmp/wt-grow-root /var/tmp/wt-grow-root.service
printf 'kind=%s\nstatus=ready\nwt_uid=%s\nwt_gid=%s\n' \
    "$WT_IMAGE_KIND" "$WT_UID" "$WT_GID" \
    > /var/lib/wt-image-result
chown root:root /var/lib/wt-image-result
chmod 0644 /var/lib/wt-image-result
phase "recipe complete; requesting VM shutdown"
