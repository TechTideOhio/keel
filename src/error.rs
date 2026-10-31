use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum KeelError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to parse JSON at {path}: {message}")]
    JsonParse { path: PathBuf, message: String },

    #[error("failed to parse TOML at {path}: {message}")]
    TomlParse { path: PathBuf, message: String },

    #[error("evidence missing at {path}: {reason}")]
    EvidenceMissing { path: PathBuf, reason: String },

    #[error("lockfile drift in {path}: expected digest {expected}, actual digest {actual}")]
    LockfileDrift {
        path: PathBuf,
        expected: String,
        actual: String,
    },

    #[error("suite blocker veto: {message}")]
    SuiteVeto { message: String },

    #[error("invalid CLI usage: {message}")]
    Usage { message: String },
}

pub type Result<T> = std::result::Result<T, KeelError>;
