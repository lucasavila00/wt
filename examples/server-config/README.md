# Server config

The sample is an install input for:

```text
scripts/install-server --config PATH
```

Copy it outside this directory and review every value. Setup writes the strict
runtime config to `/etc/wt/server.toml`. Keep the input for reinstalling the same
configuration.

The `image` section names the guest golden image. Changing strict server
settings requires `make nuke` followed by reinstalling; there is no migration
path.

Residual `[agent_tools].vsock_port` in the samples remains only until the
agent-tools residue cleanup relocates Live observation. It is not a provider
Git product.

`wt-server.kvm-e2e-install.toml` sets `test_server = true` and uses disposable
paths under `~/.config/wt/kvm-test`. Never use it with real credentials or
production workloads.
