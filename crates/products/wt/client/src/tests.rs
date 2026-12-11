use super::*;
use uuid::Uuid;
use wt_control_protocol::{Capacity, CapacityResource, SshAccess, World, WorldName, WorldStatus};

fn item(context: &str, name: &str, status: WorldStatus) -> ContextWorld {
    ContextWorld {
        context: context.to_owned(),
        disk_usage_bytes: None,
        created_by: None,
        world: World {
            world_id: Uuid::new_v4().into(),
            name: WorldName::parse(name).unwrap(),
            owner: "tester".to_owned(),
            status,
            vcpus: 2,
            memory_mib: 4096,
            disk_gib: 32,
            guest_ip: None,
            last_error: None,
            ssh: None,
        },
    }
}

#[test]
fn formats_aligned_world_columns_without_tabs() {
    let provisioning = item("local", "host-manual", WorldStatus::Provisioning);
    let mut running = item("remote-lab", "a", WorldStatus::Running);
    running.world.memory_mib = 1536;
    running.world.guest_ip = Some("192.0.2.10".to_owned());
    running.world.ssh = Some(SshAccess {
        user: "wt".to_owned(),
        host: "192.0.2.10".to_owned(),
        port: 2222,
        host_keys: Vec::new(),
    });

    let output = format_worlds(&[provisioning, running]);

    insta::assert_snapshot!(output, @r###"
    CONTEXT     NAME         STATUS        RESOURCES              DETAIL
    local       host-manual  provisioning  2 CPU · 4G · 32G       -
    remote-lab  a            running       2 CPU · 1536MiB · 32G  -
    "###);
    assert!(!output.contains('\t'));
}

#[test]
fn formats_header_for_empty_inventory() {
    insta::assert_snapshot!(format_worlds(&[]), @"CONTEXT  NAME  STATUS  RESOURCES  DETAIL");
}

#[test]
fn formats_reconciliation_error_details() {
    let mut failed = item("local", "broken", WorldStatus::Error);
    failed.world.last_error = Some("SSH endpoint identity mismatch".to_owned());

    insta::assert_snapshot!(format_worlds(&[failed]), @r###"
    CONTEXT  NAME    STATUS  RESOURCES         DETAIL
    local    broken  error   2 CPU · 4G · 32G  SSH endpoint identity mismatch; run `wt rm local.broken`
    "###);
}

#[test]
fn formats_stopped_world_with_recovery_commands() {
    let mut stopped = item("ars", "mt3", WorldStatus::Stopped);
    stopped.world.last_error = Some("guest stopped (crashed)".to_owned());
    stopped.disk_usage_bytes = Some(1536 * 1024 * 1024);

    insta::assert_snapshot!(format_worlds(&[stopped]), @r###"
    CONTEXT  NAME  STATUS   RESOURCES               DETAIL
    ars      mt3   stopped  2 CPU · 4G · 1.5G disk  guest stopped (crashed); run `wt start ars.mt3` or `wt rm ars.mt3`
    "###);
}

#[test]
fn explains_memory_capacity() {
    insta::assert_snapshot!(
        create::capacity_message(
            "ars",
            &wt_control_protocol::WorldName::parse("mt3").unwrap(),
            &Capacity {
                resource: CapacityResource::Memory,
                total: 32_000,
                reserved: 32_000,
                requested: 8_000,
            },
        ),
        @r###"
    ars has 32000 MiB of 32000 MiB world memory reserved; mt3 requests 8000 MiB.
    Free capacity with `wt ls` and `wt stop CONTEXT.WORLD` or `wt rm CONTEXT.WORLD`.
    "###
    );
}

#[test]
fn parses_ssh_target() {
    let cli = Cli::try_parse_from(["wt", "ssh", "ars.work"]).unwrap();
    let Command::Ssh { name } = cli.command else {
        panic!("expected ssh command");
    };
    assert_eq!(name, "ars.work");
}

#[test]
fn parses_start_target() {
    let cli = Cli::try_parse_from(["wt", "start", "ars.mt3"]).unwrap();
    let Command::Start { name, .. } = cli.command else {
        panic!("expected start command");
    };
    assert_eq!(name, "ars.mt3");
}

#[test]
fn parses_stop_target() {
    let cli = Cli::try_parse_from(["wt", "stop", "ars.mt3"]).unwrap();
    let Command::Stop { name, .. } = cli.command else {
        panic!("expected stop command");
    };
    assert_eq!(name, "ars.mt3");
}

#[test]
fn new_requires_a_world_name() {
    assert!(Cli::try_parse_from(["wt", "new"]).is_err());
    assert!(Cli::try_parse_from(["wt", "new", "--user-data", "recipe.yaml"]).is_err());
}

#[test]
fn parses_headless_new() {
    let cli = Cli::try_parse_from([
        "wt",
        "new",
        "scratch",
        "--context",
        "lab",
        "--vcpus",
        "4",
        "--memory",
        "8192",
        "--disk",
        "40",
        "--no-attach",
        "--json",
    ])
    .unwrap();
    let Command::New {
        name,
        context,
        vcpus,
        memory,
        disk,
        no_attach,
        json,
    } = cli.command
    else {
        panic!("expected new command")
    };
    assert_eq!(name, "scratch");
    assert_eq!(context.as_deref(), Some("lab"));
    assert_eq!((vcpus, memory, disk), (Some(4), Some(8192), Some(40)));
    assert!(no_attach && json);
}

#[test]
fn parses_exec_command_after_separator() {
    let cli = Cli::try_parse_from([
        "wt",
        "exec",
        "-t",
        "--cwd",
        "~/repo",
        "--env",
        "A=1",
        "lab.scratch",
        "--",
        "make",
        "-j",
        "4",
    ])
    .unwrap();
    let Command::Exec {
        tty,
        cwd,
        env,
        name,
        command,
    } = cli.command
    else {
        panic!("expected exec command")
    };
    assert!(tty);
    assert_eq!(cwd.as_deref(), Some("~/repo"));
    assert_eq!(env, [("A".to_owned(), "1".to_owned())]);
    assert_eq!(name, "lab.scratch");
    assert_eq!(command, ["make", "-j", "4"]);
    assert!(Cli::try_parse_from(["wt", "exec", "lab.scratch"]).is_err());
    assert!(Cli::try_parse_from(["wt", "exec", "--env", "1=x", "w", "--", "true"]).is_err());
}

#[test]
fn parses_copy_sources_and_destination() {
    let cli = Cli::try_parse_from(["wt", "cp", "-r", "a", "b", "w:dir/"]).unwrap();
    let Command::Cp { recursive, paths } = cli.command else {
        panic!("expected cp command")
    };
    assert!(recursive);
    assert_eq!(paths, ["a", "b", "w:dir/"]);
    assert!(Cli::try_parse_from(["wt", "cp", "a"]).is_err());
}

#[test]
fn serializes_world_json() {
    let mut running = item("lab", "scratch", WorldStatus::Running);
    running.world.world_id = Uuid::nil().into();
    running.world.guest_ip = Some("192.0.2.10".to_owned());
    running.world.ssh = Some(SshAccess {
        user: "wt".to_owned(),
        host: "192.0.2.10".to_owned(),
        port: 22,
        host_keys: vec!["ssh-ed25519 AAAATEST".to_owned()],
    });
    let mut stopped = item("lab", "idle", WorldStatus::Stopped);
    stopped.world.world_id = Uuid::nil().into();
    stopped.world.last_error = Some("guest stopped".to_owned());
    let worlds = [
        world_json(
            &running.context,
            &running.world,
            Some(1_610_612_736),
            Some("parent"),
        ),
        world_json(&stopped.context, &stopped.world, None, None),
    ];
    insta::assert_snapshot!(serde_json::to_string_pretty(&worlds).unwrap(), @r#"
    [
      {
        "context": "lab",
        "name": "scratch",
        "target": "lab.scratch",
        "world_id": "00000000-0000-0000-0000-000000000000",
        "status": "running",
        "vcpus": 2,
        "memory_mib": 4096,
        "disk_gib": 32,
        "disk_usage_bytes": 1610612736,
        "guest_ip": "192.0.2.10",
        "last_error": null,
        "ssh_alias": "lab.scratch-direct",
        "created_by": "parent"
      },
      {
        "context": "lab",
        "name": "idle",
        "target": "lab.idle",
        "world_id": "00000000-0000-0000-0000-000000000000",
        "status": "stopped",
        "vcpus": 2,
        "memory_mib": 4096,
        "disk_gib": 32,
        "disk_usage_bytes": null,
        "guest_ip": null,
        "last_error": "guest stopped",
        "ssh_alias": null,
        "created_by": null
      }
    ]
    "#);
}

#[test]
fn parses_git_author_values_without_losing_spaces_or_unicode() {
    assert_eq!(
        parse_git_config_value("Lucas Ávila \0".as_bytes()).unwrap(),
        Some("Lucas Ávila ".to_owned())
    );
    assert_eq!(parse_git_config_value(b"\0").unwrap(), None);
}

#[test]
fn explains_required_git_author_value() {
    insta::assert_snapshot!(
        required_git_config_error("user.email", None).to_string(),
        @"global Git user.email is required; configure it with `git config --global user.email VALUE`"
    );
}

#[test]
fn reports_build_identity_mismatches() {
    let client = wt_control_protocol::BuildIdentity {
        version: "1.0.0".to_owned(),
        commit: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
    };
    let mut server = client.clone();
    assert_eq!(build_status(&client, &server), "match");
    server.commit = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_owned();
    assert_eq!(build_status(&client, &server), "MISMATCH");
}

#[test]
fn top_level_help_guides_agents() {
    use clap::CommandFactory;
    insta::assert_snapshot!(Cli::command().render_help().to_string());
}

#[test]
fn listing_names_the_world_that_created_a_world() {
    let mut child = item("host", "child", WorldStatus::Running);
    child.created_by = Some("parent".to_owned());
    let mut failed = item("host", "failed", WorldStatus::Error);
    failed.created_by = Some("parent".to_owned());
    insta::assert_snapshot!(format_worlds(&[
        item("host", "parent", WorldStatus::Running),
        child,
        failed
    ]), @r###"
    CONTEXT  NAME    STATUS   RESOURCES         DETAIL
    host     parent  running  2 CPU · 4G · 32G  -
    host     child   running  2 CPU · 4G · 32G  created by parent
    host     failed  error    2 CPU · 4G · 32G  created by parent; world failed; run `wt rm host.failed`
    "###);
}
