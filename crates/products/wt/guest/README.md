# wt-guest

Guest contracts and provisioning operations for guests.

It owns the fixed guest identity, access helper paths, SSH host-key handling,
and the common provisioning flow for guest access, optional Git author state,
pane-observation relay install, and shared-file mounts.

Guest lifecycle decisions are implemented in this crate's product-owned module.
