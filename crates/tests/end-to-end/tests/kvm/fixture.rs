use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use wt_end_to_end_tests::cmd;

pub(crate) struct GitFixture {
    pub(crate) guest_key: PathBuf,
    pub(crate) guest_public_key: PathBuf,
}

impl GitFixture {
    pub(crate) fn create(root: &Path) -> Self {
        let guest_key = root.join("guest-client");
        generate_key(&guest_key, "");
        let guest_public_key = guest_key.with_extension("pub");
        Self {
            guest_key,
            guest_public_key,
        }
    }
}

pub(crate) fn generate_key(path: &Path, passphrase: &str) {
    run(
        cmd!(
            "ssh-keygen",
            "-q",
            "-t",
            "ed25519",
            "-N",
            passphrase,
            "-f",
            path,
        ),
        "generate test SSH key",
    );
}

pub(crate) fn run(mut command: Command, action: &str) {
    let output = command.output().unwrap();
    ensure_success(action, &output).unwrap();
}

pub(crate) fn ensure_success(action: &str, output: &Output) -> Result<(), String> {
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{action} failed: stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout).trim(),
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}
