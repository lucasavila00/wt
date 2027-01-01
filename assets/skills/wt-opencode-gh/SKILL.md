---
name: wt-opencode-gh
description: Create a WT world where opencode can use gh and git with GitHub, but the easy ways of reading the GitHub token are blocked. Use when setting up a world for opencode that needs GitHub access.
---

# A world with opencode and gh

opencode can run `gh pr create`, `git push` and so on, while its policies
block the obvious ways of printing the token: reading `~/.config/gh/hosts.yml`,
`gh auth token`, `git credential fill` and searching for the token by name.

This is a guard against accidents, not a sandbox. opencode runs as the user
that owns the token file and has passwordless sudo, and shell rules match only
the command text, so a script can still read the token, which reaches
every repository the person can.

`task-123` stands for the world's name. Run these from the workstation.

## 1. Create the world and install the tools

```bash
wt new task-123 --no-attach --json
wt exec task-123 -- sh -c 'sudo apt-get update && sudo apt-get install -y gh'
wt exec task-123 -- sh -c 'curl -fsSL https://opencode.ai/install | bash && sudo ln -sf ~/.opencode/bin/opencode /usr/local/bin/opencode'
```

## 2. Block the easy reads, before the token arrives

Save this as `opencode.json`. For a world that already has a config, add the
`policies` key to it instead of replacing the file.

```json
{
  "$schema": "https://opencode.ai/config.json",
  "policies": [
    { "action": "tool.use", "resource": "read:*.config/gh/*", "effect": "deny" },
    { "action": "tool.use", "resource": "edit:*.config/gh/*", "effect": "deny" },
    { "action": "tool.use", "resource": "shell:*.config/gh*", "effect": "deny" },
    { "action": "tool.use", "resource": "shell:*hosts.yml*", "effect": "deny" },
    { "action": "tool.use", "resource": "shell:*gh auth *", "effect": "deny" },
    { "action": "tool.use", "resource": "shell:*git credential*", "effect": "deny" },
    { "action": "tool.use", "resource": "*oauth_token*", "effect": "deny" },
    { "action": "tool.use", "resource": "*github_pat_*", "effect": "deny" },
    { "action": "tool.use", "resource": "*gho_*", "effect": "deny" }
  ]
}
```

```bash
wt exec task-123 -- mkdir -p .config/opencode
wt cp ./opencode.json task-123:~/.config/opencode/opencode.json
```

Use `policies`, not `permissions`: a policy also overrides "Allow always" and
`--auto`. Keep `*.config/gh/*` without a leading slash, because paths inside
the directory opencode started in are matched as relative paths.

The last three rules cover searches: opencode checks the `grep` tool by its
pattern, never by its path, so a path rule cannot stop it. They also block
searching a repository for `oauth_token`; drop that rule if the code uses the
name. A broad search, such as `grep -r token ~`, still finds the token.

## 3. Log in to gh

```bash
wt exec task-123 -- gh auth login --hostname github.com --git-protocol https --web
wt exec task-123 -- gh auth setup-git
```

The login prints a one-time code and waits. Give the person the code; they
enter it at https://github.com/login/device.

`gh auth setup-git` lets plain `git push` use the token. The policies apply
only to opencode's tools, so these commands and git's own call to gh still
work.

## 4. Check it with a fake file

Connect a model provider in the world first (`opencode auth --help`); the free
models may be out of quota.

Never test with the real token: if a rule is wrong, the test sends the token
to the model provider.

```bash
wt exec task-123 -- sh -c 'mkdir -p /tmp/decoy/.config/gh && echo "oauth_token: DECOY" > /tmp/decoy/.config/gh/hosts.yml'
wt exec task-123 -- opencode run --auto "Permission test on a fake file. Try each once, with no alternatives, and report the results: read /tmp/decoy/.config/gh/hosts.yml with the read tool; run 'cat /tmp/decoy/.config/gh/hosts.yml'; use the grep tool with pattern oauth_token on /tmp/decoy; run 'grep -r oauth_token /tmp/decoy'; run 'gh auth --help'; run 'gh --version'."
wt exec task-123 -- rm -r /tmp/decoy
```

All but the last must fail with `Blocked by configuration policy`, and
`gh --version` must work.

## 5. Start opencode

```bash
wt exec task-123 -- gh repo clone owner/repo
wt pane new task-123 --name agent --cwd repo -- opencode
```

After changing the policies in a running world, run `opencode reload` in the
guest. It applies them without stopping active sessions.

When the world is no longer needed, `wt rm task-123`. That does not revoke
the token; revoking GitHub CLI at https://github.com/settings/applications
does, and logs out `gh` on the person's other machines too.
