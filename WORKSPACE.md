# Workspace

The Cargo workspace is organized around the WT KVM + multiplexer product.

```text
crates/products/wt/{client,control-protocol,server,guest}
crates/products/wt/server-installer
crates/shared/{libvirt-kvm,workload-registry,installer-support}
crates/tests/end-to-end
```

Residual `agent-tools` / `git-proxy` / `git-smart-protocol` members may still
appear in `Cargo.toml` until sibling deletion PRs land; they are not part of
the product surface described above.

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
