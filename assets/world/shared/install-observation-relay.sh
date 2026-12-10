#!/bin/sh
set -eu

. /usr/local/share/wt-guest-contract

stage=/tmp/wt-guest-observation-relay
vsock_port=$(cat "$stage-vsock-port")
case "$vsock_port" in
    ''|*[!0-9]*) echo "invalid observation vsock port" >&2; exit 1 ;;
esac

test -x /usr/local/bin/wtg
cat > /etc/systemd/system/wt-observation-relay.service <<EOF
[Unit]
Description=WT pane observation relay

[Service]
Type=simple
User=$WT_USER
ExecStart=/usr/local/bin/wtg relay --vsock-port $vsock_port
Restart=on-failure
RuntimeDirectory=wt-observation
RuntimeDirectoryMode=0755
RuntimeDirectoryPreserve=restart
UMask=0077

[Install]
WantedBy=multi-user.target
EOF
rm -f "$stage-vsock-port"
systemctl daemon-reload
if ! systemctl enable --now wt-observation-relay.service; then
    systemctl status --no-pager --full wt-observation-relay.service >&2 || true
    journalctl --no-pager -u wt-observation-relay.service -n 100 >&2 || true
    exit 1
fi
