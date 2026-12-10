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

    let identity = wt_server::server_identity().unwrap();
    run_guest(
        &harness,
        &name,
        &format!(
            concat!(
                "set -eu; ",
                "test \"$(id -un)\" = wt; ",
                "test \"$(id -u)\" = {uid}; ",
                "test \"$(id -g)\" = {gid}; ",
                "test \"$(git config --get user.name)\" = 'WT E2E'; ",
                "test \"$(git config --get user.email)\" = wt@example.invalid; ",
                "systemctl is-active --quiet wt-observation-relay.service; ",
                "test ! -e /workspace; ",
                "command -v git byobu-tmux tmux wtg; ",
                "test -x /usr/bin/byobu-tmux; ",
                "test -x /usr/local/libexec/wt-guest-mount-shared-files"
            ),
            uid = identity.uid,
            gid = identity.gid,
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
        "set -eu; test \"$(findmnt --noheadings --output SOURCE,FSTYPE --mountpoint /run/wt-ssh-authorized-keys | awk 'NR == 1 { print $1 \" \" $2 }')\" = 'wt-ssh-authorized-keys virtiofs'; test -s /run/wt-ssh-authorized-keys/authorized_keys",
        "verify SSH authorized-keys share",
    );

    let stopped = timings.run("stop guest", || harness.shutdown(created.world_id));
    assert_eq!(stopped.status, WorldStatus::Stopped);
    let restarted = timings.run("restart guest", || harness.start(created.world_id));
    assert_eq!(restarted.status, WorldStatus::Running);
    harness.sync_inventory();
    run_guest(
        &harness,
        &name,
        "set -eu; systemctl is-active --quiet wt-observation-relay.service",
        "verify guest persistence after restart",
    );

    harness.restart_gateway();
    run_guest(
        &harness,
        &name,
        "set -eu; systemctl is-active --quiet wt-observation-relay.service",
        "verify gateway reconnection",
    );

    timings.run("delete guest", || harness.delete(&name));
    assert_eq!(
        count_disks(&harness.config.libvirt.worlds_dir),
        harness.initial_disks
    );
}
