#!/bin/sh
set -eu

. /var/tmp/wt-image-build.env

/bin/sh /var/tmp/wt-install-packages.sh \
    ca-certificates git

install -m 0755 /var/tmp/wt-guest-shell /usr/local/bin/wt-guest-shell
install -m 0755 /var/tmp/wt-guest-prepare /usr/local/libexec/wt-guest-prepare
install -m 0755 /var/tmp/wtg /usr/local/bin/wtg
install -m 0755 /var/tmp/wt /usr/local/bin/wt
install -m 0755 /var/tmp/wt-xdg-open /usr/local/bin/xdg-open
install -D -m 0644 /var/tmp/wt-coordinator-skill \
    /usr/local/share/wt/skills/wt-coordinator/SKILL.md
# install -d owns only the last directory, so create each parent explicitly;
# otherwise ~/.local and ~/.local/state are left owned by root.
install -d -m 0755 -o "$WT_USER" -g "$WT_GROUP" \
    "$WT_HOME/.local" "$WT_HOME/.local/state"
install -d -m 0700 -o "$WT_USER" -g "$WT_GROUP" "$WT_HOME/.local/state/wt"
# `wt` inside a world manages the worlds this world creates, through the host.
install -d -m 0700 -o "$WT_USER" -g "$WT_GROUP" "$WT_HOME/.wt"
printf 'version = 1\n\n[[contexts]]\nname = "host"\nkind = "parent_world"\n' \
    > "$WT_HOME/.wt/config.toml"
chown "$WT_USER:$WT_GROUP" "$WT_HOME/.wt/config.toml"
chmod 0600 "$WT_HOME/.wt/config.toml"
for dir in "$WT_HOME/.local" "$WT_HOME/.local/state"; do
    test "$(stat -c '%u:%g' "$dir")" = "$WT_UID:$WT_GID"
done

dpkg-query -W -f='${Package}\t${Version}\n' \
    ca-certificates cloud-guest-utils git openssh-server byobu tmux qemu-guest-agent |
    sort > /var/lib/wt-image-packages
