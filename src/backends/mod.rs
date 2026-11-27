//! Terminal session backends: local PTYs, SSH, serial and telnet.

mod local;
mod serial;
mod ssh;
mod telnet;

use std::path::Path;

use anyhow::{bail, Result};

use crate::core::config::Config;
use crate::core::profiles::{Profile, TypedOptions};
use crate::terminal::session::SessionHandle;


pub fn spawn(
    profile: &Profile,
    config: &Config,
    columns: u16,
    rows: u16,
    inherited_cwd: Option<&Path>,
) -> Result<SessionHandle> {
    match profile.typed_options(config) {
        TypedOptions::Local(options) => {
            local::spawn(&options, config, columns, rows, inherited_cwd)
        }
        TypedOptions::Ssh(options) => ssh::spawn(&options, config, columns, rows, profile),
        TypedOptions::Serial(options) => serial::spawn(&options),
        TypedOptions::Telnet(options) => telnet::spawn(&options, columns, rows),
        TypedOptions::Unknown(_) => bail!(
            "Profile type {:?} is not supported. Install a plugin that provides it.",
            profile.kind
        ),
    }
}

pub(crate) fn find_config_profile(config: &Config, id: &str) -> Option<Profile> {
    if let Some(profile) = config.profiles.iter().find(|profile| profile.id == id) {
        return Some(profile.clone());
    }
    for group in &config.groups {
        if let Some(profile) = group.profiles.iter().find(|profile| profile.id == id) {
            return Some(profile.clone());
        }
    }
    None
}