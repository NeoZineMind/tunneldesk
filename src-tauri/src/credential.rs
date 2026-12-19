use keyring::Entry;

use crate::error::{AppError, AppResult};

const SERVICE_NAME: &str = "TunnelDesk";

pub fn tunnel_password_key(tunnel_id: &str) -> String {
    format!("{SERVICE_NAME}:tunnel:{}:password", tunnel_id.trim())
}

pub fn secret_key(id: &str, passphrase: bool) -> String {
    if passphrase {
        format!("{SERVICE_NAME}:tunnel:{}:key-passphrase", id.trim())
    } else {
        tunnel_password_key(id)
    }
}

pub struct Login {
    pub fingerprint: String,
    pub secret: Option<String>,
}

pub async fn login(
    tunnel: &crate::model::TunnelConfig,
    app: Option<&dyn crate::host_key::Prompt>,
) -> AppResult<Login> {
    use crate::model::AuthMethod;
    let fingerprint = crate::host_key::resolve(&tunnel.ssh, app, false).await?;
    let secret = match tunnel.ssh.auth_method {
        AuthMethod::Password => Some(get_secret(&tunnel_password_key(&tunnel.id))?),
        AuthMethod::PrivateKey => {
            // An unencrypted key does not require a running credential store.
            let key = secret_key(&tunnel.id, true);
            get_secret(&key).ok()
        }
        AuthMethod::Agent => None,
    };
    Ok(Login {
        fingerprint,
        secret,
    })
}

pub fn save_secret(key: &str, value: &str) -> AppResult<()> {
    let entry =
        Entry::new(SERVICE_NAME, key).map_err(|error| AppError::Credential(error.to_string()))?;
    entry
        .set_password(value)
        .map_err(|error| AppError::Credential(error.to_string()))
}

pub fn get_secret(key: &str) -> AppResult<String> {
    let entry =
        Entry::new(SERVICE_NAME, key).map_err(|error| AppError::Credential(error.to_string()))?;
    entry
        .get_password()
        .map_err(|error| AppError::Credential(error.to_string()))
}

pub fn delete_secret(key: &str) -> AppResult<()> {
    let entry =
        Entry::new(SERVICE_NAME, key).map_err(|error| AppError::Credential(error.to_string()))?;
    match entry.delete_credential() {
        Ok(()) => Ok(()),
        Err(error) => {
            let message = error.to_string();
            if matches!(error, keyring::Error::NoEntry) {
                Ok(())
            } else {
                Err(AppError::Credential(message))
            }
        }
    }
}

pub fn has_secret(key: &str) -> bool {
    get_secret(key).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_stable_tunnel_password_key() {
        assert_ne!(secret_key("default", true), secret_key("default", false));
        assert_eq!(
            tunnel_password_key(" default "),
            "TunnelDesk:tunnel:default:password"
        );
    }
}
