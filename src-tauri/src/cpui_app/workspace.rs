use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::{config, model::*, validation};
use anyhow::{bail, ensure, Result};

// The editor works on a copy. The disk revision travels with that copy so an
// older form cannot silently overwrite files changed by another application.
#[derive(Clone, Default)]
pub(super) struct Workspace {
    pub settings: AppSettings,
    pub profiles: ProfilesFile,
    pub revision: String,
}

pub(super) fn revision(dir: &Path) -> Result<String> {
    let mut parts = Vec::new();
    for name in ["settings.json", "profiles.json"] {
        let bytes = std::fs::read(dir.join(name))?;
        parts.push(config::backup_revision(&bytes));
    }
    Ok(parts.join("/"))
}

impl Workspace {
    pub fn load() -> Result<Self> {
        let dir = config::app_dir()?;
        if !config::settings_path()?.try_exists()?
            && !config::profiles_path()?.try_exists()?
            && config::list_config_backups()?.is_empty()
        {
            config::load_settings()?;
            config::load_profiles()?;
        }
        let before = revision(&dir)?;
        let settings = config::load_settings_existing()?;
        let profiles = config::load_profiles_existing()?;
        let mut data = Self {
            settings,
            profiles,
            revision: before,
        };
        data.check(&dir)?;
        validation::validate_settings_with_profiles(&data.settings, &data.profiles)?;
        if !data
            .profiles
            .profiles
            .iter()
            .any(|p| p.id == data.settings.current_profile_id)
        {
            data.settings.current_profile_id = data.profiles.profiles[0].id.clone();
        }
        for p in &mut data.profiles.profiles {
            p.services.sort_by_key(|s| s.sort_order);
        }
        Ok(data)
    }

    pub fn check(&self, dir: &Path) -> Result<()> {
        ensure!(
            self.revision == revision(dir)?,
            "配置文件已被其他程序修改，请刷新后重新操作"
        );
        Ok(())
    }

    pub fn profile(&self) -> &ServiceProfile {
        &self.profiles.profiles[self.profile_index()]
    }

    pub fn profile_mut(&mut self) -> &mut ServiceProfile {
        let i = self.profile_index();
        &mut self.profiles.profiles[i]
    }

    fn profile_index(&self) -> usize {
        self.profiles
            .profiles
            .iter()
            .position(|p| p.id == self.settings.current_profile_id)
            .unwrap_or(0)
    }

    pub fn validate(&self, old: &Self) -> Result<()> {
        ensure!(
            self.profiles
                .profiles
                .iter()
                .any(|p| p.id == self.settings.current_profile_id),
            "请选择有效环境"
        );
        validation::validate_settings_with_profiles(&self.settings, &self.profiles)?;
        validation::validate_profile_changes(&self.profiles, Some(&old.profiles))?;
        Ok(())
    }

    pub fn save(&mut self, old: &Self, dir: &Path) -> Result<()> {
        config::normalize_settings_credentials(&mut self.settings);
        self.validate(old)?;
        ensure!(
            old.revision == self.revision,
            "编辑内容已过期，请重新打开编辑器"
        );
        self.check(dir)?;
        config::create_config_backup_in_dir(
            dir.join("backups"),
            old.settings.clone(),
            old.profiles.clone(),
        )?;
        config::write_configuration_pair_in_dir(dir, &self.settings, &self.profiles)?;
        self.revision = revision(dir)?;
        Ok(())
    }

    pub fn assign_ip(&self, domain: &str, except: &str) -> Result<String> {
        let services = &self.profile().services;
        if let Some(s) = services
            .iter()
            .find(|s| s.id != except && s.domain.eq_ignore_ascii_case(domain.trim()))
        {
            return Ok(s.local_ip.clone());
        }
        let taken = services
            .iter()
            .filter(|s| s.id != except)
            .map(|s| &s.local_ip)
            .collect::<HashSet<_>>();
        for n in 10..=65534 {
            let address = format!("127.77.{}.{}", n / 256, n % 256);
            if !taken.contains(&address) {
                return Ok(address);
            }
        }
        bail!("没有可用的回环地址，请手动指定")
    }

    pub fn new_service(&self) -> ServiceConfig {
        let tunnel =
            self.settings
                .tunnels
                .iter()
                .find(|t| {
                    t.id == self.settings.current_tunnel_id
                        && t.enabled
                        && validation::validate_tunnel_for_connection(t).is_ok()
                })
                .or_else(|| {
                    self.settings.tunnels.iter().find(|t| {
                        t.enabled && validation::validate_tunnel_for_connection(t).is_ok()
                    })
                })
                .unwrap_or(&self.settings.tunnels[0]);
        ServiceConfig {
            id: id("service"),
            name: String::new(),
            group: String::new(),
            remark: String::new(),
            domain: String::new(),
            port: 0,
            local_port: None,
            local_ip: String::new(),
            tunnel_id: tunnel.id.clone(),
            enabled: true,
            sort_order: self
                .profile()
                .services
                .last()
                .map_or(10, |s| s.sort_order.saturating_add(10)),
        }
    }
}

pub(super) fn id(prefix: &str) -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!(
        "{}-{}-{}",
        prefix,
        chrono::Utc::now().timestamp_micros(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

pub(super) fn port(value: &str) -> Result<u16> {
    match value.trim().parse::<u16>() {
        Ok(p) if p > 0 => Ok(p),
        _ => bail!("端口必须是 1 到 65535 的整数"),
    }
}

pub(super) fn split_domain(value: &mut String, remote: &mut String) {
    if let Some((domain, p)) = value.trim().split_once(':') {
        if !domain.is_empty() && port(p).is_ok() {
            *remote = p.to_string();
            *value = domain.to_string();
        }
    }
}
