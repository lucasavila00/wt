# Server config

The sample is an install input for:

```text
scripts/install-server --config PATH
```

Copy it outside this directory and review every value. Setup writes the strict
runtime config to `/etc/wt/server.toml`. Keep the input for reinstalling the same
configuration.

`observation.vsock_port` is the private Live observation vsock endpoint shared
by the server and world relays. Installed services use the configured value.
Development and E2E processes may override it with `WT_OBSERVATION_VSOCK_PORT`.

The `image` section names the guest golden image. Changing strict server
settings requires `make nuke` followed by reinstalling; there is no migration
path.

`wt-server.kvm-e2e-install.toml` sets `test_server = true` and uses disposable
paths under `~/.config/wt/kvm-test`. Never use it with real credentials or
production workloads.
