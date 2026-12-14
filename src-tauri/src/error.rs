use thiserror::Error;

pub type AppResult<T> = Result<T, AppError>;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("{0}")]
    Message(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("credential error: {0}")]
    Credential(String),
    #[error("SSH 主机指纹 {0}")]
    PresentedKey(String),
    #[error("{0}")]
    HostKey(String),
    #[error("ssh error: {0}")]
    Ssh(String),
}

impl From<russh::Error> for AppError {
    fn from(value: russh::Error) -> Self {
        Self::Ssh(value.to_string())
    }
}

impl From<anyhow::Error> for AppError {
    fn from(value: anyhow::Error) -> Self {
        Self::Message(value.to_string())
    }
}

pub fn to_command_error(error: AppError) -> String {
    error.to_string()
}
