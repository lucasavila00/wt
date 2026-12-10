use super::*;
use std::process::Stdio;

#[test]
#[ignore = "requires installed KVM image and host integration"]
fn guest_lifecycle() {
    let _lock = acquire_kvm_test_lock();
    let mut timings = Timings::new();
    let name = unique_name("guest");
    let mut harness = KvmHarness::new(&mut timings);

    let created = timings.run("create guest", || harness.create(&name));
    assert_eq!(created.status, WorldStatus::Running);
    assert!(created.ssh.is_some());
    harness.sync_inventory();
    assert_eq!(
        count_disks(&harness.config.libvirt.worlds_dir),
        harness.initial_disks + 1
    );

    run_guest(
        &harness,
        &name,
        concat!(
            "set -eu; ",
            "test \"$(id -un)\" = wt; ",
            "test \"$(id -u)\" = 1001; ",
            "test \"$(id -g)\" = 1001; ",
            "test \"$(git config --get user.name)\" = 'WT E2E'; ",
            "test \"$(git config --get user.email)\" = wt@example.invalid; ",
            "test -S /run/wt-agent-tool-gateway/gateway.sock; ",
            "systemctl is-active --quiet wt-agent-tool-gateway-relay.service; ",
            "test ! -e /workspace; ",
            ". /home/wt/.nvm/nvm.sh; ",
            "command -v cargo rustc go python nvm node npm uv docker; ",
            "docker compose version >/dev/null; ",
            "command -v git diffo wtg; ",
            "test -x /usr/local/libexec/wt-guest-mount-shared-files"
        ),
        "verify golden guest image",
    );

    let mut byobu = cmd!(
        "ssh",
        "-tt",
        "-F",
        harness.temp.path().join(".ssh/config"),
        format!("local.{name}"),
    )
    .env_remove("SSH_AUTH_SOCK")
    .env("TERM", "xterm-ghostty")
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()
    .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let output = guest_command(&harness, &name, "tmux has-session -t wt-host")
            .output()
            .unwrap();
        if output.status.success() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Byobu session did not start"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_terminal_stack(&harness, &name);
    run_guest(
        &harness,
        &name,
        r#"set -eu
pane_id=$(tmux new-window -d -P -F '#{pane_id}' -t wt-host -n focus-test 'exec sleep 30')
trap 'tmux kill-window -t "$pane_id"' EXIT
attempts=0
while test "$(tmux display-message -p -t "$pane_id" '#{pane_current_command}:#{pane_dead}')" != sleep:0; do
    attempts=$((attempts + 1))
    test "$attempts" -lt 100
    sleep 0.1
done
test "$(wtg pane focus wt-host "$pane_id")" = "wt-host:$pane_id"
test "$(tmux display-message -p -t wt-host '#{pane_id}')" = "$pane_id""#,
        "focus an observed Byobu pane",
    );
    let _ = byobu.kill();
    let _ = byobu.wait();

    run_guest(
        &harness,
        &name,
        concat!(
            "set -eu; ",
            "git clone https://local.test/acme/widget.git /home/wt/project; ",
            "cd /home/wt/project; git switch -c wt/guest-gateway; ",
            "printf 'guest gateway\\n' >> README.md; git commit -am 'guest gateway'; ",
            "git push -u origin wt/guest-gateway; ",
            "git switch -c outside; printf 'outside\\n' >> README.md; git commit -am outside; ",
            "! git push origin outside; git tag outside; ! git push origin refs/tags/outside"
        ),
        "use scoped Git gateway",
    );
    assert_ref(&harness.git.repository, "refs/heads/wt/guest-gateway", true);
    assert_ref(&harness.git.repository, "refs/heads/outside", false);
    assert_ref(&harness.git.repository, "refs/tags/outside", false);

    run_guest(
        &harness,
        &name,
        "set -eu; test \"$(findmnt --noheadings --output SOURCE,FSTYPE --mountpoint /run/wt-ssh-authorized-keys | awk 'NR == 1 { print $1 \" \" $2 }')\" = 'wt-ssh-authorized-keys virtiofs'; test -s /run/wt-ssh-authorized-keys/authorized_keys",
        "verify SSH authorized-keys share",
    );
    run_guest(
        &harness,
        &name,
        r#"test "$(wtg tools '{"command":{"action":"report_wt_tool_issue","description":"KVM guest fixture"}}')" = '{"type":"confirmation","data":"Recorded wtg tools report for this world."}'"#,
        "use agent tool gateway",
    );

    let stopped = timings.run("stop guest", || harness.shutdown(created.world_id));
    assert_eq!(stopped.status, WorldStatus::Stopped);
    let restarted = timings.run("restart guest", || harness.start(created.world_id));
    assert_eq!(restarted.status, WorldStatus::Running);
    harness.sync_inventory();
    run_guest(
        &harness,
        &name,
        "set -eu; git -C /home/wt/project fetch origin; test -S /run/wt-agent-tool-gateway/gateway.sock; systemctl is-active --quiet wt-agent-tool-gateway-relay.service",
        "verify guest persistence after restart",
    );

    harness.restart_gateway();
    run_guest(
        &harness,
        &name,
        "git -C /home/wt/project fetch origin",
        "verify gateway reconnection",
    );

    timings.run("delete guest", || harness.delete(&name));
    assert_eq!(
        count_disks(&harness.config.libvirt.worlds_dir),
        harness.initial_disks
    );
}

fn assert_ref(repository: &std::path::Path, reference: &str, expected: bool) {
    let status = std::process::Command::new("git")
        .args(["--git-dir"])
        .arg(repository)
        .args(["show-ref", "--verify", "--quiet", reference])
        .status()
        .unwrap();
    assert_eq!(
        status.success(),
        expected,
        "unexpected state for {reference}"
    );
}
