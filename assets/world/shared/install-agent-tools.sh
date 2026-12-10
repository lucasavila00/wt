#!/bin/sh
set -eu

. /usr/local/share/wt-guest-contract

stage=/tmp/wt-guest-agent-tools
vsock_port=$(cat "$stage-vsock-port")
case "$vsock_port" in
    ''|*[!0-9]*) echo "invalid agent tool vsock port" >&2; exit 1 ;;
esac

test -x /usr/local/bin/wtg
cat > /etc/systemd/system/wt-agent-tool-gateway-relay.service <<EOF
[Unit]
Description=WT agent tool relay

[Service]
Type=simple
User=$WT_USER
ExecStart=/usr/local/bin/wtg relay --vsock-port $vsock_port
Restart=on-failure
RuntimeDirectory=wt-agent-tool-gateway
RuntimeDirectoryMode=0755
RuntimeDirectoryPreserve=restart
UMask=0077

[Install]
WantedBy=multi-user.target
EOF
rm -f "$stage-vsock-port"
systemctl daemon-reload
if ! systemctl enable --now wt-agent-tool-gateway-relay.service; then
    systemctl status --no-pager --full wt-agent-tool-gateway-relay.service >&2 || true
    journalctl --no-pager -u wt-agent-tool-gateway-relay.service -n 100 >&2 || true
    exit 1
fi
