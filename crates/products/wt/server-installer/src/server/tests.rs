use super::*;

struct FailedRunner;

impl Runner for FailedRunner {
    fn output(&self, _command: std::process::Command) -> Result<std::process::Output> {
        Ok(std::process::Command::new("/bin/sh")
            .args(["-c", "printf 'unit does not exist' >&2; exit 1"])
            .output()?)
    }
}

#[test]
fn absent_obsolete_units_are_already_disabled() {
    let temp = tempfile::tempdir().unwrap();
    let absent = temp.path().join("obsolete.service");
    disable_obsolete_unit(&FailedRunner, "obsolete.service", &absent).unwrap();

    fs::write(&absent, "obsolete").unwrap();
    insta::assert_snapshot!(
        disable_obsolete_unit(&FailedRunner, "obsolete.service", &absent)
            .unwrap_err()
            .to_string(),
        @"disable superseded WT service obsolete.service: unit does not exist"
    );
}

#[test]
fn setup_messages_explain_the_operation() {
    insta::assert_snapshot!(phase_message("Preparing host state"), @"==> Preparing host state");
    insta::assert_snapshot!(success_message(Path::new("./server.toml")), @"
    WT server is ready.
    Config: ./server.toml
    Service started: wts
    Next: configure a WT client, then run `wt new`.
    ");
}

#[test]
fn config_drift_message_explains_recovery() {
    insta::assert_snapshot!(
        config_drift_message(Path::new("./server.toml")),
        @"
    installed server config differs from install input

    Installed runtime config: /etc/wt/server.toml
    Install input: ./server.toml

    /etc/wt/server.toml is the runtime contract, materialized from install input.
    The installer leaves a differing file in place.

    Accidental change: re-run with the install input that produced the current server:
      scripts/install-server --config ./server.toml

    Intentional change: clear WT server state, then reinstall:
      make clear   # or: scripts/clear
      scripts/install-server --config ./server.toml

    `make clear` destroys every wt-* domain and removes generated runtime state
    (config, worlds, database, and generated SSH inventory). It keeps
    the verified golden image, installed services and credentials, source downloads,
    and caches.
    "
    );
}

#[test]
fn service_unit_drift_requires_a_runtime_reset() {
    let path = Path::new("/etc/systemd/system/wts.service");
    assert!(!service_unit_needs_replacement(path, b"same", b"same", false).unwrap());
    assert!(service_unit_needs_replacement(path, b"old", b"new", true).unwrap());
    insta::assert_snapshot!(
        service_unit_needs_replacement(path, b"old", b"new", false)
            .unwrap_err()
            .to_string(),
        @"service unit drift at /etc/systemd/system/wts.service; run make clear before reinstalling"
    );
}

#[test]
fn services_use_the_canonical_identity() {
    let input = toml::from_str::<InstallInput>(
        r#"
version = 1
test_server = false
[capacity]
version = 1
limits = { vcpus = 4, memory_mib = 8192, disk_gib = 128 }
[image]
source_url = "https://example.test/image"
source_sha256 = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
path = "/var/lib/wt/host.qcow2"
build_memory_mib = 1024
build_vcpus = 1
build_disk_gib = 8
[libvirt]
network = "default"
worlds_dir = "/var/lib/wt/worlds"
[observation]
vsock_port = 18017
[guest]
boot_timeout_seconds = 30
readiness_timeout_seconds = 30
[install]
binary_dir = "/opt/wt bin"
"#,
    )
    .unwrap();
    let server = input.materialize();
    let unit = String::from_utf8(server_service(&server)).unwrap();
    insta::assert_snapshot!(unit, @r###"
    [Unit]
    Description=WT server daemon
    Wants=network-online.target
    After=network-online.target libvirtd.service

    [Service]
    Type=simple
    User=wt
    Group=wt
    Environment="HOME=/home/wt"
    Environment="WT_OBSERVATION_VSOCK_PORT=18017"
    ExecStart="/opt/wt bin/wts" serve
    Restart=on-failure
    RuntimeDirectory=wt
    RuntimeDirectoryMode=0700
    UMask=0077

    [Install]
    WantedBy=multi-user.target
    "###);
}
