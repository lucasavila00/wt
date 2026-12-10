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

Residual `[agent_tools]` stanzas in the samples remain only until sibling
cleanup PRs remove the gateway stack. They are not part of the KVM +
multiplexer product narrative.

`wt-server.kvm-e2e-install.toml` sets `test_server = true` and uses disposable
paths under `~/.config/wt/kvm-test`. Never use it with real credentials or
production workloads.
