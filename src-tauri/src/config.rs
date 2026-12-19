use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use chrono::Local;

use crate::credential;
use crate::error::{AppError, AppResult};
use crate::model::{
    AppSettings, ConfigBackupFile, ConfigBackupInfo, ConfigRestoreResult, ProfilesFile, APP_NAME,
    DEFAULT_TUNNEL_ID, PROFILES_SCHEMA_VERSION, SETTINGS_SCHEMA_VERSION,
};

pub fn app_dir() -> AppResult<PathBuf> {
    let dir = platform_app_dir()?;
    fs::create_dir_all(&dir)?;
    fs::create_dir_all(dir.join("logs"))?;
    fs::create_dir_all(dir.join("backups"))?;
    Ok(dir)
}

#[cfg(target_os = "windows")]
fn platform_app_dir() -> AppResult<PathBuf> {
    let appdata = std::env::var("APPDATA")
        .map_err(|_| crate::error::AppError::Message(String::from("APPDATA is not set")))?;
    Ok(PathBuf::from(appdata).join(APP_NAME))
}

#[cfg(target_os = "macos")]
fn platform_app_dir() -> AppResult<PathBuf> {
    let home = std::env::var("HOME")
        .map_err(|_| crate::error::AppError::Message(String::from("HOME is not set")))?;
    Ok(PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join(APP_NAME))
}

#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
fn platform_app_dir() -> AppResult<PathBuf> {
    if let Ok(data_home) = std::env::var("XDG_DATA_HOME") {
        return Ok(PathBuf::from(data_home).join(APP_NAME));
    }
    let home = std::env::var("HOME")
        .map_err(|_| crate::error::AppError::Message(String::from("HOME is not set")))?;
    Ok(PathBuf::from(home)
        .join(".local")
        .join("share")
        .join(APP_NAME))
}

pub fn settings_path() -> AppResult<PathBuf> {
    Ok(app_dir()?.join("settings.json"))
}

pub fn profiles_path() -> AppResult<PathBuf> {
    Ok(app_dir()?.join("profiles.json"))
}

pub fn logs_dir() -> AppResult<PathBuf> {
    Ok(app_dir()?.join("logs"))
}

pub fn backups_dir() -> AppResult<PathBuf> {
    Ok(app_dir()?.join("backups"))
}

pub fn load_settings() -> AppResult<AppSettings> {
    read_settings_or_default(settings_path()?)
}

#[cfg(feature = "cpui-ui")]
pub(crate) fn load_settings_existing() -> AppResult<AppSettings> {
    read_settings_existing(settings_path()?)
}

#[cfg(feature = "tauri-ui")]
pub fn save_settings(settings: &AppSettings) -> AppResult<()> {
    let mut normalized = settings.clone();
    normalize_settings_credentials(&mut normalized);
    write_json_atomic(settings_path()?, &normalized)?;
    crate::monitor::configure(&normalized.behavior);
    Ok(())
}

pub fn load_profiles() -> AppResult<ProfilesFile> {
    read_profiles_or_default(profiles_path()?)
}

#[cfg(feature = "cpui-ui")]
pub(crate) fn load_profiles_existing() -> AppResult<ProfilesFile> {
    read_profiles_existing(profiles_path()?)
}

#[cfg(feature = "tauri-ui")]
pub fn save_profiles(profiles: &ProfilesFile) -> AppResult<()> {
    write_json_atomic(profiles_path()?, profiles)
}

pub fn load_profiles_from_path(path: PathBuf) -> AppResult<ProfilesFile> {
    let content = fs::read_to_string(path)?;
    load_profiles_from_content(&content)
}

pub fn load_profiles_from_content(content: &str) -> AppResult<ProfilesFile> {
    let mut value: serde_json::Value = serde_json::from_str(content)?;
    validate_source_version(&value, PROFILES_SCHEMA_VERSION, "profiles")?;
    migrate_profiles_value(&mut value);
    Ok(serde_json::from_value(value)?)
}

pub fn save_profiles_to_path(path: PathBuf, profiles: &ProfilesFile) -> AppResult<()> {
    write_json_atomic(path, profiles)
}

pub fn create_config_backup() -> AppResult<PathBuf> {
    create_config_backup_in_dir(backups_dir()?, load_settings()?, load_profiles()?)
}

pub fn create_config_backup_in_dir(
    backup_dir: PathBuf,
    settings: AppSettings,
    profiles: ProfilesFile,
) -> AppResult<PathBuf> {
    create_config_backup_in_dir_protected(backup_dir, settings, profiles, &[])
}

fn create_config_backup_in_dir_protected(
    backup_dir: PathBuf,
    settings: AppSettings,
    profiles: ProfilesFile,
    protected_ids: &[&str],
) -> AppResult<PathBuf> {
    fs::create_dir_all(&backup_dir)?;
    let created_at = Local::now();
    let timestamp = created_at.format("%Y%m%d-%H%M%S");
    let mut candidate = backup_dir.join(format!("{timestamp}-config.json"));
    let mut suffix = 1;
    while candidate.exists() {
        candidate = backup_dir.join(format!("{timestamp}-{suffix}-config.json"));
        suffix += 1;
    }

    let backup = ConfigBackupFile {
        schema_version: 1,
        created_at: created_at.to_rfc3339(),
        settings,
        profiles,
    };
    write_json_atomic(candidate.clone(), &backup)?;
    let generated_id = candidate
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let mut protected = protected_ids.to_vec();
    protected.push(generated_id);
    prune_config_backups_in_dir(&backup_dir, 20, &protected)?;
    Ok(candidate)
}

pub fn list_config_backups() -> AppResult<Vec<ConfigBackupInfo>> {
    list_config_backups_in_dir(backups_dir()?)
}

pub fn list_config_backups_in_dir(backup_dir: PathBuf) -> AppResult<Vec<ConfigBackupInfo>> {
    fs::create_dir_all(&backup_dir)?;
    let mut backups = fs::read_dir(backup_dir)?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let metadata = entry.metadata().ok()?;
            if !metadata.is_file() {
                return None;
            }
            let file_name = entry.file_name().to_string_lossy().to_string();
            if !file_name.ends_with("-config.json") {
                return None;
            }
            let id = file_name.trim_end_matches(".json").to_string();
            let path = entry.path();
            let created_at = read_backup_created_at(&path)
                .unwrap_or_else(|| backup_created_at_from_file_name(&file_name));
            Some(ConfigBackupInfo {
                id,
                file_name,
                created_at,
            })
        })
        .collect::<Vec<_>>();
    backups.sort_by(|left, right| right.created_at.cmp(&left.created_at));
    Ok(backups)
}

#[cfg(feature = "tauri-ui")]
pub fn restore_config_backup(backup_id: String) -> AppResult<ConfigRestoreResult> {
    restore_config_backup_checked(backup_id, None)
}

pub(crate) fn restore_config_backup_checked(
    backup_id: String,
    expected: Option<&str>,
) -> AppResult<ConfigRestoreResult> {
    let result = restore_config_backup_in_dir(&app_dir()?, &backup_id, expected)?;
    crate::monitor::configure(&result.settings.behavior);
    Ok(result)
}

fn restore_config_backup_in_dir(
    directory: &Path,
    backup_id: &str,
    expected: Option<&str>,
) -> AppResult<ConfigRestoreResult> {
    // Read and validate the selected bytes before any backup rotation or file writes.
    let backup_dir = directory.join("backups");
    let bytes = fs::read(config_backup_path_in_dir(&backup_dir, backup_id)?)?;
    if expected.is_some_and(|value| value != backup_revision(&bytes)) {
        return Err(AppError::Message(
            "REVISION_CONFLICT: 所选备份已变化，请重新打开备份列表".into(),
        ));
    }
    let mut backup: ConfigBackupFile = serde_json::from_slice(&bytes)?;
    validation_for_restore(&backup)?;
    normalize_settings_credentials(&mut backup.settings);
    let before = create_config_backup_in_dir_protected(
        backup_dir,
        read_settings_or_default(directory.join("settings.json"))?,
        read_profiles_or_default(directory.join("profiles.json"))?,
        &[backup_id],
    )?;
    write_configuration_pair_in_dir(directory, &backup.settings, &backup.profiles).map_err(
        |error| AppError::Message(format!("{error}; 恢复前备份保存在 {}", before.display())),
    )?;
    Ok(ConfigRestoreResult {
        settings: backup.settings,
        profiles: backup.profiles,
    })
}

pub fn delete_config_backup(backup_id: String) -> AppResult<()> {
    let path = config_backup_path(backup_id)?;
    if !path.exists() {
        return Err(AppError::Message(String::from("Backup not found")));
    }
    fs::remove_file(path)?;
    Ok(())
}

pub(crate) fn backup_revision(bytes: &[u8]) -> String {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hash);
    format!("{:016x}", hash.finish())
}

fn config_backup_path(backup_id: String) -> AppResult<PathBuf> {
    config_backup_path_in_dir(&backups_dir()?, &backup_id)
}

pub(crate) fn config_backup_path_in_dir(directory: &Path, backup_id: &str) -> AppResult<PathBuf> {
    if backup_id.is_empty()
        || backup_id.contains("..")
        || !backup_id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
    {
        return Err(AppError::Message(String::from("Invalid backup id")));
    }
    Ok(directory.join(format!("{backup_id}.json")))
}

fn read_backup_created_at(path: &Path) -> Option<String> {
    let content = fs::read_to_string(path).ok()?;
    let value = serde_json::from_str::<serde_json::Value>(&content).ok()?;
    value
        .get("createdAt")
        .and_then(serde_json::Value::as_str)
        .map(String::from)
}

fn backup_created_at_from_file_name(file_name: &str) -> String {
    file_name
        .split("-config.json")
        .next()
        .unwrap_or(file_name)
        .to_string()
}

fn prune_config_backups_in_dir(
    backup_dir: &Path,
    keep: usize,
    protected_ids: &[&str],
) -> AppResult<()> {
    let backups = list_config_backups_in_dir(backup_dir.to_path_buf())?;
    let mut remaining = backups.len();
    for backup in backups.into_iter().rev() {
        if remaining <= keep {
            break;
        }
        if protected_ids.contains(&backup.id.as_str()) {
            continue;
        }
        let path = backup_dir.join(format!("{}.json", backup.id));
        if path.exists() {
            fs::remove_file(path)?;
        }
        remaining -= 1;
    }
    Ok(())
}

pub(crate) fn validation_for_restore(backup: &ConfigBackupFile) -> AppResult<()> {
    if backup.schema_version != 1 {
        return Err(AppError::Message(
            "Unsupported backup schema version".into(),
        ));
    }
    crate::validation::validate_settings_with_profiles(&backup.settings, &backup.profiles)?;
    if !backup
        .profiles
        .profiles
        .iter()
        .any(|p| p.id == backup.settings.current_profile_id)
    {
        return Err(AppError::Message(
            "Current profile does not exist in backup".into(),
        ));
    }
    Ok(())
}

fn validate_source_version(value: &serde_json::Value, current: u32, name: &str) -> AppResult<()> {
    let version = value.get("schemaVersion");
    if version.is_none()
        || version
            .and_then(serde_json::Value::as_u64)
            .is_some_and(|v| v == 1 || v == u64::from(current))
    {
        return Ok(());
    }
    Err(AppError::Message(format!(
        "Unsupported {name} schemaVersion: {}",
        version.unwrap()
    )))
}

fn read_settings_or_default(path: PathBuf) -> AppResult<AppSettings> {
    if !path.exists() {
        let mut value = AppSettings::default();
        normalize_settings_credentials(&mut value);
        write_json_atomic(path, &value)?;
        return Ok(value);
    }
    read_settings_existing(path)
}

fn read_settings_existing(path: PathBuf) -> AppResult<AppSettings> {
    let content = fs::read_to_string(path)?;
    let mut value: serde_json::Value = serde_json::from_str(&content)?;
    validate_source_version(&value, SETTINGS_SCHEMA_VERSION, "settings")?;
    migrate_settings_value(&mut value);
    let mut settings: AppSettings = serde_json::from_value(value)?;
    migrate_password_credentials(&settings);
    normalize_settings_credentials(&mut settings);
    Ok(settings)
}

fn read_profiles_or_default(path: PathBuf) -> AppResult<ProfilesFile> {
    if !path.exists() {
        let value = ProfilesFile::default();
        write_json_atomic(path, &value)?;
        return Ok(value);
    }
    read_profiles_existing(path)
}

fn read_profiles_existing(path: PathBuf) -> AppResult<ProfilesFile> {
    let content = fs::read_to_string(path)?;
    load_profiles_from_content(&content)
}

fn migrate_settings_value(value: &mut serde_json::Value) {
    let Some(object) = value.as_object_mut() else {
        return;
    };

    object.insert(
        String::from("schemaVersion"),
        serde_json::Value::from(SETTINGS_SCHEMA_VERSION),
    );

    let legacy_ssh = object.remove("ssh").unwrap_or_else(default_ssh_value);
    object
        .entry(String::from("currentTunnelId"))
        .or_insert_with(|| serde_json::Value::String(String::from(DEFAULT_TUNNEL_ID)));

    object.entry(String::from("tunnels")).or_insert_with(|| {
        serde_json::json!([
            {
                "id": DEFAULT_TUNNEL_ID,
                "name": "Default Tunnel",
                "enabled": true,
                "ssh": legacy_ssh
            }
        ])
    });

    let behavior = object
        .entry(String::from("behavior"))
        .or_insert_with(|| serde_json::json!({}));
    if let Some(behavior) = behavior.as_object_mut() {
        behavior
            .entry(String::from("startMinimized"))
            .or_insert(serde_json::Value::Bool(false));
        behavior
            .entry(String::from("autoStartProfile"))
            .or_insert(serde_json::Value::Bool(false));
        behavior
            .entry(String::from("launchAtLogin"))
            .or_insert(serde_json::Value::Bool(false));
        behavior
            .entry(String::from("autoRepairOnStart"))
            .or_insert(serde_json::Value::Bool(false));
        behavior
            .entry(String::from("cleanupOnExit"))
            .or_insert(serde_json::Value::Bool(true));
        behavior
            .entry(String::from("themeMode"))
            .or_insert_with(|| serde_json::Value::String(String::from("system")));
        behavior
            .entry(String::from("closeAction"))
            .or_insert_with(|| serde_json::Value::String(String::from("ask")));
    }
}

fn migrate_profiles_value(value: &mut serde_json::Value) {
    let Some(object) = value.as_object_mut() else {
        return;
    };

    object.insert(
        String::from("schemaVersion"),
        serde_json::Value::from(PROFILES_SCHEMA_VERSION),
    );

    if let Some(profiles) = object
        .get_mut("profiles")
        .and_then(serde_json::Value::as_array_mut)
    {
        for profile in profiles {
            let Some(profile) = profile.as_object_mut() else {
                continue;
            };
            if let Some(services) = profile
                .get_mut("services")
                .and_then(serde_json::Value::as_array_mut)
            {
                for (index, service) in services.iter_mut().enumerate() {
                    if let Some(service) = service.as_object_mut() {
                        service.entry(String::from("tunnelId")).or_insert_with(|| {
                            serde_json::Value::String(String::from(DEFAULT_TUNNEL_ID))
                        });
                        service
                            .entry(String::from("group"))
                            .or_insert_with(|| serde_json::Value::String(String::new()));
                        service.entry(String::from("sortOrder")).or_insert_with(|| {
                            serde_json::Value::Number(serde_json::Number::from(
                                ((index + 1) * 10) as u64,
                            ))
                        });
                    }
                }
            }
        }
    }
}

fn default_ssh_value() -> serde_json::Value {
    serde_json::json!({
        "host": "",
        "port": 22,
        "username": "",
        "authMethod": "password",
        "identityFile": "",
        "passwordCredentialKey": "",
        "keyPassphraseCredentialKey": "",
        "serverAliveInterval": 30,
        "serverAliveCountMax": 3
    })
}

pub fn normalize_settings_credentials(settings: &mut AppSettings) {
    for tunnel in &mut settings.tunnels {
        tunnel.ssh.password_credential_key = credential::tunnel_password_key(&tunnel.id);
        tunnel.ssh.key_passphrase_credential_key = credential::secret_key(&tunnel.id, true);
    }
}

fn migrate_password_credentials(settings: &AppSettings) {
    for tunnel in &settings.tunnels {
        let legacy_key = tunnel.ssh.password_credential_key.trim();
        let canonical_key = credential::tunnel_password_key(&tunnel.id);
        if legacy_key.is_empty()
            || legacy_key == canonical_key
            || credential::has_secret(&canonical_key)
        {
            continue;
        }

        if let Ok(value) = credential::get_secret(legacy_key) {
            let _ = credential::save_secret(&canonical_key, &value);
        }
    }
}

pub(crate) fn write_json_atomic<T>(path: PathBuf, value: &T) -> AppResult<()>
where
    T: serde::Serialize,
{
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let content = serde_json::to_string_pretty(value)?;
    fs::write(&tmp, content)?;
    fs::rename(tmp, path)?;
    Ok(())
}

pub(crate) fn write_configuration_pair_in_dir(
    directory: &Path,
    settings: &AppSettings,
    profiles: &ProfilesFile,
) -> AppResult<()> {
    let settings_path = directory.join("settings.json");
    let previous = match fs::read(&settings_path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let mut normalized = settings.clone();
    normalize_settings_credentials(&mut normalized);
    write_json_atomic(settings_path.clone(), &normalized)?;
    if let Err(error) = write_json_atomic(directory.join("profiles.json"), profiles) {
        let rollback = match previous {
            Some(bytes) => {
                let temporary = settings_path.with_extension("recovery.tmp");
                fs::write(&temporary, bytes).and_then(|_| fs::rename(temporary, settings_path))
            }
            None => fs::remove_file(settings_path),
        };
        return match rollback {
            Ok(()) => Err(error),
            Err(failure) => Err(AppError::Message(format!(
                "{error}; rollback failed: {failure}"
            ))),
        };
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_v1_settings_to_default_tunnel() {
        let mut value = serde_json::json!({
            "schemaVersion": 1,
            "currentProfileId": "default",
            "ssh": {
                "host": "jump.example.com",
                "port": 22,
                "username": "developer",
                "authMethod": "password",
                "identityFile": "",
                "passwordCredentialKey": "legacy-key",
                "keyPassphraseCredentialKey": "",
                "serverAliveInterval": 30,
                "serverAliveCountMax": 3
            },
                "behavior": {
                    "startMinimized": false,
                    "autoRepairOnStart": false,
                    "cleanupOnExit": true
            }
        });

        migrate_settings_value(&mut value);
        let settings: AppSettings = serde_json::from_value(value).unwrap();

        assert_eq!(settings.schema_version, SETTINGS_SCHEMA_VERSION);
        assert_eq!(settings.current_tunnel_id, DEFAULT_TUNNEL_ID);
        assert_eq!(settings.tunnels.len(), 1);
        assert_eq!(settings.tunnels[0].ssh.host, "jump.example.com");
        assert_eq!(
            settings.tunnels[0].ssh.password_credential_key,
            "legacy-key"
        );
        assert_eq!(
            settings.behavior.theme_mode,
            crate::model::ThemeMode::System
        );
        assert_eq!(
            settings.behavior.close_action,
            crate::model::CloseAction::Ask
        );
        assert!(!settings.behavior.auto_start_profile);
        assert!(!settings.behavior.launch_at_login);
    }

    #[test]
    fn normalizes_tunnel_password_keys() {
        let mut settings = AppSettings::default();
        settings.tunnels[0].ssh.password_credential_key = String::from("frontend-controlled-key");

        normalize_settings_credentials(&mut settings);

        assert_eq!(
            settings.tunnels[0].ssh.password_credential_key,
            "TunnelDesk:tunnel:default:password"
        );
    }

    #[test]
    fn migrates_v1_profiles_to_default_tunnel() {
        let mut value = serde_json::json!({
            "schemaVersion": 1,
            "profiles": [
                {
                    "id": "default",
                    "name": "Default Profile",
                    "enabled": true,
                    "services": [
                        {
                            "id": "mysql",
                            "name": "MySQL",
                            "domain": "mysql.example.internal",
                            "port": 3306,
                            "localIp": "127.77.0.10",
                            "enabled": true
                        }
                    ]
                }
            ]
        });

        migrate_profiles_value(&mut value);
        let profiles: ProfilesFile = serde_json::from_value(value).unwrap();

        assert_eq!(profiles.schema_version, PROFILES_SCHEMA_VERSION);
        assert_eq!(
            profiles.profiles[0].services[0].tunnel_id,
            DEFAULT_TUNNEL_ID
        );
        assert_eq!(profiles.profiles[0].services[0].group, "");
        assert_eq!(profiles.profiles[0].services[0].sort_order, 10);
    }

    #[test]
    fn creates_config_backup_with_timestamped_name() {
        let temp = tempfile::tempdir().unwrap();
        let backup_dir = temp.path().join("backups");

        let backup = create_config_backup_in_dir(
            backup_dir,
            AppSettings::default(),
            ProfilesFile::default(),
        )
        .unwrap();
        let file_name = backup.file_name().and_then(|name| name.to_str()).unwrap();

        assert!(backup.exists());
        assert!(file_name.ends_with("-config.json"));
    }

    #[test]
    fn prunes_old_config_backups() {
        let temp = tempfile::tempdir().unwrap();
        let backup_dir = temp.path().join("backups");

        for _ in 0..22 {
            create_config_backup_in_dir(
                backup_dir.clone(),
                AppSettings::default(),
                ProfilesFile::default(),
            )
            .unwrap();
        }

        let backups = list_config_backups_in_dir(backup_dir).unwrap();
        assert_eq!(backups.len(), 20);
    }

    #[test]
    fn unknown_settings_versions_are_rejected_without_modifying_the_source() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("settings.json");
        let content = br#"{"schemaVersion":999,"futureField":"preserve"}"#;
        fs::write(&path, content).unwrap();
        assert!(read_settings_or_default(path.clone()).is_err());
        assert_eq!(fs::read(path).unwrap(), content);
    }

    #[test]
    fn existing_configuration_readers_do_not_create_missing_files() {
        let root = tempfile::tempdir().unwrap();
        let settings = root.path().join("settings.json");
        let profiles = root.path().join("profiles.json");
        assert!(read_settings_existing(settings.clone()).is_err());
        assert!(read_profiles_existing(profiles.clone()).is_err());
        assert!(!settings.exists());
        assert!(!profiles.exists());
    }

    #[test]
    fn unknown_profiles_versions_are_rejected_before_migration() {
        for version in [
            serde_json::json!(999),
            serde_json::json!(null),
            serde_json::json!("2"),
        ] {
            let content = serde_json::json!({"schemaVersion":version,"profiles":[]}).to_string();
            assert!(load_profiles_from_content(&content).is_err());
        }
    }

    fn ordinary_restore_fixture() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let mut settings = AppSettings::default();
        normalize_settings_credentials(&mut settings);
        settings.tunnels[0].ssh.host = "current.example.invalid".into();
        let mut profiles = ProfilesFile::default();
        profiles.profiles[0].name = "Before restore".into();
        write_json_atomic(root.path().join("settings.json"), &settings).unwrap();
        write_json_atomic(root.path().join("profiles.json"), &profiles).unwrap();
        for day in 1..=20 {
            let mut historical = profiles.clone();
            historical.profiles[0].name = format!("History {day}");
            let mut historical_settings = settings.clone();
            historical_settings.tunnels[0].ssh.host = format!("history{day}.example.invalid");
            let backup = ConfigBackupFile {
                schema_version: 1,
                created_at: format!("2000-01-{day:02}T00:00:00Z"),
                settings: historical_settings,
                profiles: historical,
            };
            write_json_atomic(
                root.path()
                    .join("backups")
                    .join(format!("200001{day:02}-000000-config.json")),
                &backup,
            )
            .unwrap();
        }
        root
    }

    #[test]
    fn ordinary_restore_preserves_its_oldest_selected_backup_and_undo() {
        let root = ordinary_restore_fixture();
        let selected = "20000101-000000-config";
        let result = restore_config_backup_in_dir(root.path(), selected, None).unwrap();
        assert_eq!(result.profiles.profiles[0].name, "History 1");
        assert!(root
            .path()
            .join("backups/20000101-000000-config.json")
            .exists());
        let backups = list_config_backups_in_dir(root.path().join("backups")).unwrap();
        assert_eq!(backups.len(), 20);
        assert!(backups.iter().any(|backup| {
            let saved: ConfigBackupFile = serde_json::from_slice(
                &fs::read(root.path().join("backups").join(&backup.file_name)).unwrap(),
            )
            .unwrap();
            saved.profiles.profiles[0].name == "Before restore"
        }));
    }

    #[test]
    fn ordinary_restore_rolls_back_both_files_when_profiles_cannot_be_written() {
        let root = ordinary_restore_fixture();
        let settings_before = fs::read(root.path().join("settings.json")).unwrap();
        let profiles_before = fs::read(root.path().join("profiles.json")).unwrap();
        fs::create_dir(root.path().join("profiles.json.tmp")).unwrap();
        assert!(restore_config_backup_in_dir(root.path(), "20000101-000000-config", None).is_err());
        assert_eq!(
            fs::read(root.path().join("settings.json")).unwrap(),
            settings_before
        );
        assert_eq!(
            fs::read(root.path().join("profiles.json")).unwrap(),
            profiles_before
        );
        assert!(root
            .path()
            .join("backups/20000101-000000-config.json")
            .exists());
    }

    #[test]
    fn invalid_restore_does_not_rotate_or_change_current_configuration() {
        let root = ordinary_restore_fixture();
        let settings_before = fs::read(root.path().join("settings.json")).unwrap();
        fs::write(
            root.path().join("backups/20000101-000000-config.json"),
            b"invalid backup",
        )
        .unwrap();
        let before = list_config_backups_in_dir(root.path().join("backups"))
            .unwrap()
            .into_iter()
            .map(|b| b.id)
            .collect::<Vec<_>>();
        assert!(restore_config_backup_in_dir(root.path(), "20000101-000000-config", None).is_err());
        let after = list_config_backups_in_dir(root.path().join("backups"))
            .unwrap()
            .into_iter()
            .map(|b| b.id)
            .collect::<Vec<_>>();
        assert_eq!(before, after);
        assert_eq!(
            fs::read(root.path().join("settings.json")).unwrap(),
            settings_before
        );
    }

    #[test]
    fn newly_created_backup_is_kept_even_with_future_dated_existing_backups() {
        let root = ordinary_restore_fixture();
        for entry in fs::read_dir(root.path().join("backups")).unwrap() {
            let path = entry.unwrap().path();
            let mut backup: ConfigBackupFile =
                serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            backup.created_at = backup.created_at.replace("2000-", "9999-");
            write_json_atomic(path, &backup).unwrap();
        }
        let newest = create_config_backup_in_dir(
            root.path().join("backups"),
            AppSettings::default(),
            ProfilesFile::default(),
        )
        .unwrap();
        assert!(newest.exists());
        assert_eq!(
            list_config_backups_in_dir(root.path().join("backups"))
                .unwrap()
                .len(),
            20
        );
    }
}
