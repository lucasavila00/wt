//! `wt new NAME`: world creation without the interactive form.

use anyhow::{bail, Result};
use wt_client::config::{ClientConfig, Context};
use wt_control_protocol::{
    ApiRequest, CreateWorld, ErrorCode, Operation, Outcome, Response, WorldName,
};

use super::form::{DEFAULT_DISK_GIB, DEFAULT_MEMORY_MIB, DEFAULT_VCPUS};
use super::{capacity_message, Created};
use crate::git_author::read_git_author;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) name: String,
    pub(crate) context: Option<String>,
    pub(crate) vcpus: Option<u32>,
    pub(crate) memory_mib: Option<u64>,
    pub(crate) disk_gib: Option<u64>,
}

/// Creates a world and returns once the server reports it ready for SSH.
/// Progress goes to standard error; nothing prompts.
pub(crate) fn run(config: &ClientConfig, request: Request) -> Result<Created> {
    let context = select_context(config, request.context.as_deref())?;
    let name = WorldName::parse(request.name)?;
    let author = read_git_author()?;
    let create = CreateWorld {
        name,
        vcpus: request.vcpus.unwrap_or(DEFAULT_VCPUS),
        memory_mib: request.memory_mib.unwrap_or(DEFAULT_MEMORY_MIB),
        disk_gib: request.disk_gib.unwrap_or(DEFAULT_DISK_GIB),
        git_user_name: author.name,
        git_user_email: author.email,
    };
    let outcome = wt_client::transport::call_outcome_with_progress(
        context,
        &ApiRequest::new(Operation::CreateWorld(create.clone())),
        |message| eprintln!("{message}"),
    )?;
    match outcome {
        Outcome::Ok { response } => {
            let Response::World { world } = *response else {
                bail!("helper returned the wrong response to create");
            };
            Ok(Created {
                context: context.name.clone(),
                world: *world,
            })
        }
        Outcome::Error { error } if error.code == ErrorCode::Capacity => match &error.capacity {
            Some(capacity) => bail!(capacity_message(&context.name, &create.name, capacity)),
            None => bail!("server returned a capacity error without capacity details"),
        },
        Outcome::Error { error } => Err(wt_client::transport::rejection(context, &error).into()),
    }
}

fn select_context<'a>(config: &'a ClientConfig, name: Option<&str>) -> Result<&'a Context> {
    match (name, config.contexts.as_slice()) {
        (Some(name), _) => config
            .context(name)
            .ok_or_else(|| anyhow::anyhow!("unknown context: {name}")),
        (None, [only]) => Ok(only),
        (None, []) => bail!("no contexts are configured in ~/.wt/config.toml"),
        (None, contexts) => {
            let names = contexts
                .iter()
                .map(|context| context.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            bail!("--context is required when several contexts are configured: {names}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wt_client::config::ContextKind;

    fn config(names: &[&str]) -> ClientConfig {
        ClientConfig {
            contexts: names
                .iter()
                .map(|name| Context {
                    name: (*name).to_owned(),
                    kind: ContextKind::BareMetalLocal,
                })
                .collect(),
        }
    }

    #[test]
    fn selects_the_only_context_or_the_named_one() {
        assert_eq!(
            select_context(&config(&["local"]), None).unwrap().name,
            "local"
        );
        let two = config(&["local", "lab"]);
        assert_eq!(select_context(&two, Some("lab")).unwrap().name, "lab");
        insta::assert_snapshot!(
            select_context(&two, None).unwrap_err(),
            @"--context is required when several contexts are configured: local, lab"
        );
        insta::assert_snapshot!(select_context(&two, Some("x")).unwrap_err(), @"unknown context: x");
    }
}
