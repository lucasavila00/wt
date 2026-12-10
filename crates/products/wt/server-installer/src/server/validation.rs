use super::load_install_input;
use anyhow::{bail, Result};
use std::path::Path;

pub(crate) fn validate(input_path: &Path) -> Result<()> {
    let _ = load_install_input(input_path)?;
    Ok(())
}

pub(crate) fn validate_e2e(input_path: &Path) -> Result<()> {
    let (input, _, _) = load_install_input(input_path)?;
    if !input.test_server {
        bail!(
            "refusing destructive E2E setup: {} has test_server = false",
            input_path.display()
        );
    }
    Ok(())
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
    Ok(())
}
