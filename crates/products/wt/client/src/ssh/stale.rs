use super::has_alias;
use crate::inventory::ContextWorld;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Qualified names of worlds with SSH access that the managed inventory
/// does not contain yet, or whose host, port, or host keys differ from it.
pub fn stale_worlds(worlds: &[ContextWorld]) -> Vec<String> {
    match std::env::var_os("HOME") {
        Some(home) => stale_in_home(&PathBuf::from(home), worlds),
        None => worlds
            .iter()
            .filter(|item| has_alias(item))
            .map(ContextWorld::qualified_name)
            .collect(),
    }
}

fn stale_in_home(home: &Path, worlds: &[ContextWorld]) -> Vec<String> {
    let managed = home.join(".ssh").join("wt");
    let endpoints = fs::read_to_string(managed.join("config"))
        .map(|text| inventory_endpoints(&text))
        .unwrap_or_default();
    let host_keys = fs::read_to_string(managed.join("known_hosts"))
        .map(|text| inventory_host_keys(&text))
        .unwrap_or_default();
    worlds
        .iter()
        .filter(|item| has_alias(item))
        .filter(|item| {
            let ssh = item.world.ssh.as_ref().expect("filtered SSH access");
            let qualified = item.qualified_name();
            let endpoint_matches = endpoints
                .get(&qualified)
                .is_some_and(|(host, port)| host == &ssh.host && port == &ssh.port.to_string());
            let keys_match = !ssh.host_keys.is_empty()
                && ssh.host_keys.iter().all(|key| {
                    let mut fields = key.split_whitespace();
                    matches!((fields.next(), fields.next()), (Some(kind), Some(data))
                    if host_keys.get(&qualified).is_some_and(|known| {
                        known.iter().any(|(known_kind, known_data)| {
                            known_kind == kind && known_data == data
                        })
                    }))
                });
            !(endpoint_matches && keys_match)
        })
        .map(ContextWorld::qualified_name)
        .collect()
}

/// Host name and port of each `Host` block in the generated inventory,
/// keyed by alias.
fn inventory_endpoints(text: &str) -> HashMap<String, (String, String)> {
    let mut endpoints: HashMap<String, (String, String)> = HashMap::new();
    let mut alias: Option<String> = None;
    for line in text.lines() {
        if let Some(host) = line.strip_prefix("Host ") {
            alias = Some(host.trim().to_owned());
            continue;
        }
        let Some(alias) = &alias else {
            continue;
        };
        let mut fields = line.split_whitespace();
        let endpoint = endpoints.entry(alias.clone()).or_default();
        match (fields.next(), fields.next()) {
            (Some("HostName"), Some(value)) => endpoint.0 = value.to_owned(),
            (Some("Port"), Some(value)) => endpoint.1 = value.to_owned(),
            _ => {}
        }
    }
    endpoints
}

/// Host keys of each alias in the generated known-hosts file, as
/// (key kind, key data) pairs.
fn inventory_host_keys(text: &str) -> HashMap<String, Vec<(String, String)>> {
    let mut host_keys: HashMap<String, Vec<(String, String)>> = HashMap::new();
    for line in text.lines() {
        if line.starts_with('#') {
            continue;
        }
        let mut fields = line.split_whitespace();
        if let (Some(alias), Some(kind), Some(data)) = (fields.next(), fields.next(), fields.next())
        {
            host_keys
                .entry(alias.to_owned())
                .or_default()
                .push((kind.to_owned(), data.to_owned()));
        }
    }
    host_keys
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ClientConfig, Context as ClientContext, ContextKind};
    use crate::ssh::sync_in_home;
    use uuid::Uuid;
    use wt_control_protocol::{SshAccess, World, WorldName, WorldStatus};

    fn local_config() -> ClientConfig {
        ClientConfig {
            contexts: vec![ClientContext {
                name: "local".into(),
                kind: ContextKind::BareMetalLocal,
            }],
        }
    }

    fn world(name: &str, host_key: &str) -> ContextWorld {
        ContextWorld {
            context: "local".into(),
            disk_usage_bytes: None,
            created_by: None,
            world: World {
                world_id: Uuid::new_v4().into(),
                name: WorldName::parse(name).unwrap(),
                owner: "lucas".into(),
                status: WorldStatus::Running,
                vcpus: 2,
                memory_mib: 4096,
                disk_gib: 32,
                guest_ip: Some("192.0.2.2".into()),
                last_error: None,
                ssh: Some(SshAccess {
                    user: "wt".into(),
                    host: "192.0.2.2".into(),
                    port: 22,
                    host_keys: vec![format!("ssh-ed25519 {host_key} guest")],
                }),
            },
        }
    }

    #[test]
    fn stale_worlds_reports_missing_and_changed_ssh_access() {
        let temp = tempfile::tempdir().unwrap();
        let config = local_config();
        let alpha = world("alpha", "KEYA");
        let beta = world("beta", "KEYB");

        assert_eq!(
            stale_in_home(temp.path(), &[alpha.clone(), beta.clone()]),
            ["local.alpha", "local.beta"]
        );

        sync_in_home(temp.path(), &config, &[alpha.clone(), beta.clone()]).unwrap();
        assert!(stale_in_home(temp.path(), &[alpha.clone(), beta.clone()]).is_empty());

        let mut moved = alpha.clone();
        moved.world.ssh.as_mut().unwrap().host = "192.0.2.9".into();
        assert_eq!(
            stale_in_home(temp.path(), &[moved, beta.clone()]),
            ["local.alpha"]
        );

        let mut rekeyed = alpha.clone();
        rekeyed.world.ssh.as_mut().unwrap().host_keys = vec!["ssh-ed25519 OTHER guest".into()];
        assert_eq!(
            stale_in_home(temp.path(), &[rekeyed, beta.clone()]),
            ["local.alpha"]
        );

        let mut keyless = alpha.clone();
        keyless.world.ssh.as_mut().unwrap().host_keys.clear();
        assert_eq!(stale_in_home(temp.path(), &[keyless]), ["local.alpha"]);

        let mut stopped = alpha;
        stopped.world.status = WorldStatus::Stopped;
        assert!(stale_in_home(temp.path(), &[stopped]).is_empty());
    }
}
