use super::*;
use uuid::Uuid;
use wt_control_protocol::{SshAccess, WorldName};

fn context(kind: ContextKind) -> Context {
    Context {
        name: "lab".into(),
        kind,
    }
}

fn world(status: WorldStatus) -> World {
    World {
        world_id: Uuid::nil().into(),
        name: WorldName::parse("scratch").unwrap(),
        owner: "tester".into(),
        status,
        vcpus: 2,
        memory_mib: 4096,
        disk_gib: 32,
        guest_ip: Some("192.0.2.2".into()),
        last_error: None,
        ssh: Some(SshAccess {
            user: "wt".into(),
            host: "192.0.2.2".into(),
            port: 22,
            host_keys: vec!["ssh-ed25519 AAAATEST guest".into()],
        }),
    }
}

fn access(kind: ContextKind) -> Access {
    Access::new(&context(kind), &world(WorldStatus::Running)).unwrap()
}

fn render(access: &Access, args: Vec<String>) -> String {
    let path = access._known_hosts.path().display().to_string();
    args.join("\n").replace(&path, "[KNOWN_HOSTS]")
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

#[test]
fn access_pins_only_the_world_host_keys() {
    let access = access(ContextKind::BareMetalLocal);
    let known_hosts = std::fs::read_to_string(access._known_hosts.path()).unwrap();
    assert_eq!(known_hosts, "lab.scratch ssh-ed25519 AAAATEST\n");
}

#[test]
fn exec_runs_through_the_context_jump_host() {
    let access = access(ContextKind::BareMetalSsh {
        host: "wt-server".into(),
    });
    let request = ExecRequest {
        command: strings(&["make", "test"]),
        ..ExecRequest::default()
    };
    insta::assert_snapshot!(render(&access, exec_args(&access, &request)), @r#"
    -T
    -o
    HostName=192.0.2.2
    -o
    User=wt
    -o
    Port=22
    -o
    HostKeyAlias=lab.scratch
    -o
    UserKnownHostsFile="[KNOWN_HOSTS]"
    -o
    StrictHostKeyChecking=yes
    -o
    Compression=yes
    -o
    ServerAliveInterval=30
    -o
    ServerAliveCountMax=3
    -o
    PasswordAuthentication=no
    -o
    KbdInteractiveAuthentication=no
    -o
    ProxyJump=wt-server
    -o
    RemoteCommand=none
    --
    lab.scratch-direct
    'make' 'test'
    "#);
}

#[test]
fn local_exec_disables_jump_hosts_and_can_request_a_tty() {
    let access = access(ContextKind::BareMetalLocal);
    let request = ExecRequest {
        tty: true,
        command: strings(&["bash"]),
        ..ExecRequest::default()
    };
    let args = exec_args(&access, &request);
    assert_eq!(args[0], "-tt");
    assert!(args.contains(&"ProxyJump=none".to_owned()));
    assert!(args.contains(&"Compression=no".to_owned()));
}

#[test]
fn remote_command_quotes_every_value() {
    let request = ExecRequest {
        tty: false,
        cwd: Some("~/src/it's here".into()),
        env: vec![("GREETING".into(), "a b'c $HOME".into())],
        command: strings(&["sh", "-c", "echo \"$GREETING\" > out; exit 3"]),
    };
    insta::assert_snapshot!(
        remote_command(&request),
        @r#"cd -- "$HOME"/'src/it'\''s here' && export GREETING='a b'\''c $HOME' && 'sh' '-c' 'echo "$GREETING" > out; exit 3'"#
    );
}

#[test]
fn remote_command_resolves_home_and_absolute_directories() {
    let home = ExecRequest {
        cwd: Some("~".into()),
        command: strings(&["pwd"]),
        ..ExecRequest::default()
    };
    assert_eq!(remote_command(&home), "cd -- \"$HOME\" && 'pwd'");
    let absolute = ExecRequest {
        cwd: Some("/tmp".into()),
        command: strings(&["pwd"]),
        ..ExecRequest::default()
    };
    assert_eq!(remote_command(&absolute), "cd -- '/tmp' && 'pwd'");
}

#[test]
fn parses_environment_assignments() {
    assert_eq!(
        parse_env("TOKEN=a=b").unwrap(),
        ("TOKEN".to_owned(), "a=b".to_owned())
    );
    assert_eq!(
        parse_env("_X1=").unwrap(),
        ("_X1".to_owned(), String::new())
    );
    insta::assert_snapshot!(parse_env("TOKEN").unwrap_err(), @r#"expected KEY=VALUE, got "TOKEN""#);
    insta::assert_snapshot!(parse_env("1X=y").unwrap_err(), @r#"invalid environment variable name "1X""#);
    insta::assert_snapshot!(parse_env("A;B=y").unwrap_err(), @r#"invalid environment variable name "A;B""#);
}

#[test]
fn parses_copy_operands_like_scp() {
    assert_eq!(
        Operand::parse("lab.scratch:~/x"),
        Operand::World {
            target: "lab.scratch".into(),
            path: "~/x".into()
        }
    );
    assert_eq!(
        Operand::parse("scratch:"),
        Operand::World {
            target: "scratch".into(),
            path: String::new()
        }
    );
    assert_eq!(Operand::parse("./a:b"), Operand::Local("./a:b".into()));
    assert_eq!(Operand::parse(":x"), Operand::Local(":x".into()));
    assert_eq!(Operand::parse("plain"), Operand::Local("plain".into()));
}

#[test]
fn plans_uploads_and_downloads() {
    let upload = CopyPlan::new(&strings(&["a", "b"]), "scratch:dir/").unwrap();
    assert_eq!(
        upload,
        CopyPlan {
            target: "scratch".into(),
            upload: true,
            sources: strings(&["a", "b"]),
            destination: "dir/".into(),
        }
    );
    let download = CopyPlan::new(&strings(&["lab.scratch:a", "lab.scratch:b"]), ".").unwrap();
    assert_eq!(
        download,
        CopyPlan {
            target: "lab.scratch".into(),
            upload: false,
            sources: strings(&["a", "b"]),
            destination: ".".into(),
        }
    );
}

#[test]
fn rejects_copies_without_exactly_one_world_side() {
    let error = |sources: &[&str], destination: &str| {
        CopyPlan::new(&strings(sources), destination)
            .unwrap_err()
            .to_string()
    };
    insta::assert_snapshot!(error(&["a"], "b"), @"one side of `wt cp` must be a world path such as WORLD:PATH");
    insta::assert_snapshot!(error(&["w:a"], "w:b"), @"`wt cp` copies between the workstation and one world; sources must be local when the destination is a world");
    insta::assert_snapshot!(error(&["w:a", "v:b"], "."), @r#"`wt cp` copies from one world at a time; got "w" and "v""#);
    insta::assert_snapshot!(error(&["w:a", "b"], "."), @r#"source "b" is local but the destination is local too; use WORLD:PATH for the world side"#);
}

#[test]
fn copy_preserves_modes_and_addresses_the_world_side() {
    let access = access(ContextKind::BareMetalLocal);
    let upload = CopyPlan::new(&strings(&["./id_ed25519"]), "scratch:~/.ssh/").unwrap();
    let args = copy_args(&access, &upload, true);
    assert_eq!(&args[..2], ["-p", "-r"]);
    assert_eq!(
        &args[args.len() - 3..],
        ["--", "./id_ed25519", "lab.scratch-direct:~/.ssh/"]
    );
    let download = CopyPlan::new(&strings(&["scratch:out.json"]), ".").unwrap();
    let args = copy_args(&access, &download, false);
    assert_eq!(args[0], "-p");
    assert_ne!(args[1], "-r");
    assert_eq!(
        &args[args.len() - 3..],
        ["--", "lab.scratch-direct:out.json", "."]
    );
}

#[test]
fn refuses_worlds_without_ssh_access() {
    let local = context(ContextKind::BareMetalLocal);
    let error = |status| {
        Access::new(&local, &world(status))
            .err()
            .unwrap()
            .to_string()
    };
    insta::assert_snapshot!(error(WorldStatus::Stopped), @"world lab.scratch is stopped; run `wt start lab.scratch`");
    insta::assert_snapshot!(error(WorldStatus::Provisioning), @"world lab.scratch has no SSH access in status provisioning");
}

#[test]
fn run_reports_exit_codes_and_signals() {
    assert_eq!(run("sh", &strings(&["-c", "exit 7"])).unwrap(), 7);
    assert_eq!(
        run("sh", &strings(&["-c", "kill -TERM $$"])).unwrap(),
        128 + 15
    );
}
