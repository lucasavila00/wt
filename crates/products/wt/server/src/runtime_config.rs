use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use wt_libvirt_kvm::{MachineConfig, SharedMounts};

pub const DEFAULT_OBSERVATION_VSOCK_PORT: u32 = wt_observation::VSOCK_PORT;
pub const OBSERVATION_VSOCK_PORT_ENV: &str = wt_observation::VSOCK_PORT_ENV;

pub const SERVER_CONFIG_PATH: &str = "/etc/wt/server.toml";
pub const SSH_AUTHORIZED_KEYS_SHARE_DIR: &str = "/home/wt/.ssh/.wt-authorized-keys";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    pub version: u32,
    #[serde(default)]
    pub test_server: bool,
    pub image: ImageConfig,
    pub libvirt: ServerLibvirtConfig,
    pub observation: ObservationConfig,
    pub guest: GuestConfig,
    pub install: InstallConfig,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ObservationConfig {
    #[serde(default = "default_observation_vsock_port")]
    pub vsock_port: u32,
}

fn default_observation_vsock_port() -> u32 {
    DEFAULT_OBSERVATION_VSOCK_PORT
}

/// Golden image path used by the server at runtime.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ImageConfig {
    pub path: PathBuf,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ServerLibvirtConfig {
    pub network: String,
    pub worlds_dir: PathBuf,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GuestConfig {
    pub boot_timeout_seconds: u64,
    pub readiness_timeout_seconds: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InstallConfig {
    pub binary_dir: PathBuf,
}

impl ServerConfig {
    pub fn load() -> Result<Self, String> {
        Self::load_runtime_from(Path::new(SERVER_CONFIG_PATH))
    }

    pub fn load_runtime_from(path: &Path) -> Result<Self, String> {
        let mut config = Self::load_from(path)?;
        let generation = crate::image_generation::resolve(&config.image.path)?;
        config.image.path = generation.image;
        Ok(config)
    }

    pub fn load_from(path: &Path) -> Result<Self, String> {
        let contents = std::fs::read_to_string(path)
            .map_err(|error| format!("read config {}: {error}", path.display()))?;
        let mut config: Self = toml::from_str(&contents)
            .map_err(|error| format!("parse config {}: {error}", path.display()))?;
        if let Some(port) =
            wt_observation::vsock_port_from_env().map_err(|error| error.to_string())?
        {
            config.observation.vsock_port = port;
        }
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err(format!(
                "unsupported config version {}; expected 1",
                self.version
            ));
        }
        for (name, path) in [
            ("image.path", &self.image.path),
            ("libvirt.worlds_dir", &self.libvirt.worlds_dir),
            ("install.binary_dir", &self.install.binary_dir),
        ] {
            if !path.is_absolute() {
                return Err(format!("{name} must be an absolute path"));
            }
            if path == Path::new("/")
                || path.components().any(|component| {
                    !matches!(component, Component::RootDir | Component::Normal(_))
                })
            {
                return Err(format!(
                    "{name} must be an absolute normalized path below /"
                ));
            }
        }
        if self.image.path.extension().and_then(|value| value.to_str()) != Some("qcow2") {
            return Err("image.path must end in .qcow2".to_owned());
        }
        let image_dir = self
            .image
            .path
            .parent()
            .ok_or_else(|| "image.path must have a parent directory".to_owned())?;
        for (left_name, left, right_name, right) in [
            (
                "image directory",
                image_dir,
                "libvirt.worlds_dir",
                self.libvirt.worlds_dir.as_path(),
            ),
            (
                "image directory",
                image_dir,
                "install.binary_dir",
                self.install.binary_dir.as_path(),
            ),
            (
                "libvirt.worlds_dir",
                self.libvirt.worlds_dir.as_path(),
                "install.binary_dir",
                self.install.binary_dir.as_path(),
            ),
        ] {
            if left.starts_with(right) || right.starts_with(left) {
                return Err(format!("{left_name} and {right_name} must not overlap"));
            }
        }
        if self.libvirt.network.trim().is_empty() {
            return Err("libvirt.network must not be empty".to_owned());
        }
        self.validate_observation()?;
        if self.guest.boot_timeout_seconds == 0 || self.guest.readiness_timeout_seconds == 0 {
            return Err("guest timeout values must be greater than zero".to_owned());
        }
        Ok(())
    }

    pub fn machine_config(&self, identity: wt_guest::GuestIdentity) -> MachineConfig {
        MachineConfig {
            image: self.image.path.clone(),
            worlds_dir: self.libvirt.worlds_dir.clone(),
            worlds_owner_uid: identity.uid,
            network: self.libvirt.network.clone(),
            boot_timeout: Duration::from_secs(self.guest.boot_timeout_seconds),
            shared_mounts: Some(self.shared_mounts()),
        }
    }

    pub fn host_config(&self, identity: wt_guest::GuestIdentity) -> wt_guest::HostConfig {
        wt_guest::HostConfig {
            observation: wt_guest::ObservationConfig {
                vsock_port: self.observation.vsock_port,
            },
            identity,
        }
    }

    fn shared_mounts(&self) -> SharedMounts {
        SharedMounts {
            ssh_authorized_keys: PathBuf::from(SSH_AUTHORIZED_KEYS_SHARE_DIR),
        }
    }

    fn validate_observation(&self) -> Result<(), String> {
        if self.observation.vsock_port == 0 || self.observation.vsock_port == u32::MAX {
            return Err("observation.vsock_port must be a concrete nonzero port".to_owned());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    const VALID: &str = r#"
version = 1

[image]
path = "/var/lib/wt/images/host.qcow2"

[libvirt]
network = "default"
worlds_dir = "/var/lib/libvirt/images/wt"

[observation]

[guest]
boot_timeout_seconds = 300
readiness_timeout_seconds = 900

[install]
binary_dir = "/usr/local/bin"
"#;

    fn parse(value: &str) -> Result<(ServerConfig, MachineConfig), String> {
        let config: ServerConfig = toml::from_str(value).map_err(|error| error.to_string())?;
        config.validate()?;
        let machine = config.machine_config(wt_guest::GuestIdentity { uid: 990, gid: 990 });
        Ok((config, machine))
    }

    #[test]
    fn complete_config_is_valid() {
        let (config, machine) = parse(VALID).unwrap();
        assert_eq!(
            config.observation.vsock_port,
            DEFAULT_OBSERVATION_VSOCK_PORT
        );
        assert_eq!(machine.image, Path::new("/var/lib/wt/images/host.qcow2"));
        assert_eq!(machine.network, "default");
        assert_eq!(
            machine.shared_mounts,
            Some(SharedMounts {
                ssh_authorized_keys: PathBuf::from(SSH_AUTHORIZED_KEYS_SHARE_DIR),
            })
        );
    }

    #[test]
    fn test_server_uses_ssh_authorized_keys_share() {
        let (_config, machine) = parse(&format!("test_server = true\n{VALID}")).unwrap();
        assert_eq!(
            machine.shared_mounts.unwrap(),
            SharedMounts {
                ssh_authorized_keys: PathBuf::from(SSH_AUTHORIZED_KEYS_SHARE_DIR),
            }
        );
    }

    #[test]
    fn runtime_load_pins_one_image_generation() {
        let directory = tempfile::tempdir().unwrap();
        let image = directory.path().join("host.qcow2");
        let generations = crate::image_generation::generations_path(&image);
        let first = generations.join("first");
        let second = generations.join("second");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir(&second).unwrap();
        let current = crate::image_generation::current_path(&image);
        symlink("host.qcow2.generations/first", &current).unwrap();
        let config_path = directory.path().join("server.toml");
        std::fs::write(
            &config_path,
            VALID.replace(
                "/var/lib/wt/images/host.qcow2",
                &image.display().to_string(),
            ),
        )
        .unwrap();

        let pinned = ServerConfig::load_runtime_from(&config_path).unwrap();
        std::fs::remove_file(&current).unwrap();
        symlink("host.qcow2.generations/second", &current).unwrap();
        let refreshed = ServerConfig::load_runtime_from(&config_path).unwrap();

        assert_eq!(pinned.image.path, first.join("host.qcow2"));
        assert_eq!(refreshed.image.path, second.join("host.qcow2"));
    }

    #[test]
    fn missing_and_unknown_fields_fail() {
        assert!(parse(&VALID.replace("readiness_timeout_seconds = 900\n", "")).is_err());
        assert!(parse(&VALID.replace(
            "readiness_timeout_seconds = 900",
            "readiness_timeout_seconds = 900\nfallback = true"
        ))
        .is_err());
        assert!(parse(&VALID.replace("[observation]", "[observation]\nunknown = true")).is_err());
    }

    #[test]
    fn invalid_values_fail() {
        assert!(parse(&VALID.replace("/usr/local/bin", "relative/bin")).is_err());
        assert!(parse(&VALID.replace("/usr/local/bin", "/")).is_err());
        assert!(parse(&VALID.replace("/usr/local/bin", "/usr/../bin")).is_err());
        assert!(parse(&VALID.replace("/usr/local/bin", "/var/lib/wt")).is_err());
        assert!(parse(&VALID.replace(
            "readiness_timeout_seconds = 900",
            "readiness_timeout_seconds = 0"
        ))
        .is_err());
        assert!(parse(&VALID.replace("[observation]", "[observation]\nvsock_port = 0")).is_err());
        assert!(parse(&VALID.replace(
            "path = \"/var/lib/wt/images/host.qcow2\"",
            "path = \"/var/lib/wt/images/host.qcow2\"\nsource_url = \"https://example.com/img\""
        ))
        .is_err());
    }
}
