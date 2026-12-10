# Workspace

The Cargo workspace is organized around the WT KVM + multiplexer product.

```text
crates/products/wt/{client,control-protocol,server,guest,observation}
crates/products/wt/server-installer
crates/shared/{libvirt-kvm,workload-registry,installer-support,world}
crates/tests/end-to-end
```

`wt-observation` owns Live pane observation (host intake + guest relay protocol).
`wt-guest` owns guest lifecycle. `wt-libvirt-kvm` owns the supported machine
implementation and transport contract. `wt-workload-registry` owns persisted
workload state and capacity.

Useful commands:

```text
cargo check --workspace
cargo run -p wt-client -- --help
cargo run -p wt-server-installer --bin wts -- --help
cargo run -p wt-client --features guest --bin wtg -- --help
```
