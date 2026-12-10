#!/bin/sh
set -eu

ssh_keys_mount=/run/wt-ssh-authorized-keys

escape_fstab_path() {
    printf '%s' "$1" | sed -e 's/\\/\\134/g' -e 's/ /\\040/g' -e 's/	/\\011/g'
}

if ! findmnt --noheadings --mountpoint "$ssh_keys_mount" >/dev/null; then
    install -d -m 0700 -o root -g root "$ssh_keys_mount"
fi

ssh_keys_entry="wt-ssh-authorized-keys $(escape_fstab_path "$ssh_keys_mount") virtiofs ro,nosuid,nodev,noexec 0 0"
tag=${ssh_keys_entry%% *}
rest=${ssh_keys_entry#* }
mountpoint=${rest%% *}
if ! grep -Fqx -- "$ssh_keys_entry" /etc/fstab; then
    if awk -v tag="$tag" -v target="$mountpoint" \
        '$1 == tag || $2 == target { found = 1 } END { exit !found }' /etc/fstab; then
        echo "conflicting shared-file mount in /etc/fstab for $tag or $mountpoint" >&2
        exit 1
    fi
    printf '%s\n' "$ssh_keys_entry" >> /etc/fstab
fi
if ! findmnt --noheadings --mountpoint "$mountpoint" >/dev/null; then
    mount -- "$mountpoint"
fi
mounted=$(findmnt --noheadings --output SOURCE,FSTYPE --mountpoint "$mountpoint" |
    awk 'NR == 1 { print $1 " " $2 }')
if test "$mounted" != "$tag virtiofs"; then
    echo "expected virtiofs tag $tag at $mountpoint; found ${mounted:-nothing}" >&2
    exit 1
fi

test -f "$ssh_keys_mount/authorized_keys" || {
    echo "SSH access share does not contain authorized_keys" >&2
    exit 1
}
