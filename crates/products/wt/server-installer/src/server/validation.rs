use super::{load_install_input, validate_agent_tools_files};
use anyhow::{bail, Context, Result};
use nix::unistd::{chown, Gid};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

const E2E_FIXTURE_DIRECTORY: &str = "/home/wt/.config/wt/kvm-test";

pub(crate) fn validate(input_path: &Path) -> Result<()> {
    let (input, _, _) = load_install_input(input_path)?;
    validate_agent_tools_files(&input)
}

pub(crate) fn validate_e2e(input_path: &Path) -> Result<()> {
    let (input, _, _) = load_install_input(input_path)?;
    if !input.test_server {
        bail!(
            "refusing destructive E2E setup: {} has test_server = false",
            input_path.display()
        );
    }
    validate_agent_tools_files(&input)
}

pub(crate) fn prepare_e2e(input_path: &Path) -> Result<()> {
    let input =
        crate::install_input::InstallInput::load_from(input_path).map_err(anyhow::Error::msg)?;
    if !input.test_server {
        bail!(
            "refusing E2E fixture preparation: {} has test_server = false",
            input_path.display()
        );
    }
    prepare_test_provider_fixtures(&input)?;
    validate_agent_tools_files(&input)
}

fn prepare_test_provider_fixtures(input: &crate::install_input::InstallInput) -> Result<()> {
    for (_, provider) in input.agent_tools.providers() {
        for path in [
            &provider.api_token_file,
            &provider.ssh_private_key_file,
            &provider.ssh_public_key_file,
        ] {
            require_test_fixture_path(path)?;
            let parent = path.parent().ok_or_else(|| {
                anyhow::anyhow!("test fixture path has no parent: {}", path.display())
            })?;
            fs::create_dir_all(parent)?;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
            set_test_fixture_group(parent)?;
        }
        if !provider.api_token_file.exists() {
            let mut token = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&provider.api_token_file)?;
            token.write_all(b"not-a-real-token\n")?;
            token.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        if !provider.ssh_private_key_file.exists() {
            let status = Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-f"])
                .arg(&provider.ssh_private_key_file)
                .status()
                .context("create disposable E2E SSH key")?;
            if !status.success() {
                bail!("create disposable E2E SSH key failed: {status}");
            }
        }
        if !provider.ssh_public_key_file.exists() {
            bail!(
                "missing public key for disposable E2E SSH key: {}",
                provider.ssh_public_key_file.display()
            );
        }
        for path in [
            &provider.api_token_file,
            &provider.ssh_private_key_file,
            &provider.ssh_public_key_file,
        ] {
            set_test_fixture_group(path)?;
        }
    }
    Ok(())
}

fn require_test_fixture_path(path: &Path) -> Result<()> {
    if path.starts_with(E2E_FIXTURE_DIRECTORY) {
        Ok(())
    } else {
        bail!(
            "E2E fixture path must be below {E2E_FIXTURE_DIRECTORY}: {}",
            path.display()
        )
    }
}

fn set_test_fixture_group(path: &Path) -> Result<()> {
    chown(path, None, Some(Gid::from_raw(wt_guest::GUEST_GID)))
        .with_context(|| format!("set WT group on E2E fixture {}", path.display()))
}
