//! Validated user preferences and atomic, same-directory configuration writes.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use tempfile::NamedTempFile;
use thiserror::Error;

use crate::model::PlayerPreference;

const CONFIG_BYTE_LIMIT: u64 = 65_536;

pub(crate) fn valid_application_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 20
        && id.bytes().all(|byte| byte.is_ascii_digit())
        && matches!(id.parse::<u64>(), Ok(1..=u64::MAX))
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub discord_application_id: Option<String>,
    pub sharing_enabled: bool,
    pub player: PlayerPreference,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            discord_application_id: None,
            sharing_enabled: true,
            player: PlayerPreference::Automatic,
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<(), ConfigError> {
        if let Some(id) = &self.discord_application_id {
            if !valid_application_id(id) {
                return Err(ConfigError::InvalidApplicationId);
            }
        }
        Ok(())
    }
}

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("Discord application ID must contain 1–20 ASCII digits and fit a nonzero u64")]
    InvalidApplicationId,
    #[error("configuration at {path} exceeds 65536 bytes")]
    TooLarge { path: PathBuf },
    #[error("configuration at {path} must be a regular file")]
    NotRegular { path: PathBuf },
    #[error("could not determine the user-local configuration directory")]
    DirectoryUnavailable,
    #[error("invalid TOML configuration at {path}; check syntax, field names, and field types")]
    Parse { path: PathBuf },
    #[error("invalid configuration at {path}: {source}")]
    Validation {
        path: PathBuf,
        #[source]
        source: Box<ConfigError>,
    },
    #[error("could not serialize configuration for {path}")]
    Serialize { path: PathBuf },
    #[error("could not {operation} configuration at {path}: {source}")]
    Io {
        operation: &'static str,
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// Locate preferences without creating directories or files.
/// macOS: `~/Library/Application Support/app.cadence-presence.desktop/config.toml`.
pub fn config_path() -> Result<PathBuf, ConfigError> {
    // macOS directory identity matches the independent app's bundle identifier.
    ProjectDirs::from("app", "cadence-presence", "desktop")
        .map(|dirs| dirs.config_local_dir().join("config.toml"))
        .ok_or(ConfigError::DirectoryUnavailable)
}

/// Missing files use defaults; all other errors leave the user's file untouched.
pub fn load(path: &Path) -> Result<Config, ConfigError> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    // Open nonblocking *before* examining the opened handle. A pre-open path
    // check could race a FIFO replacement and block indefinitely.
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Config::default()),
        Err(error) => return Err(io_error(path, "read", error)),
    };
    if !file
        .metadata()
        .map_err(|error| io_error(path, "inspect", error))?
        .is_file()
    {
        return Err(ConfigError::NotRegular {
            path: path.to_path_buf(),
        });
    }
    let mut bytes = Vec::new();
    file.take(CONFIG_BYTE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| io_error(path, "read", error))?;
    if bytes.len() as u64 > CONFIG_BYTE_LIMIT {
        return Err(ConfigError::TooLarge {
            path: path.to_path_buf(),
        });
    }
    let text = std::str::from_utf8(&bytes).map_err(|error| {
        io_error(
            path,
            "read",
            io::Error::new(io::ErrorKind::InvalidData, error),
        )
    })?;
    // Parser diagnostics can quote arbitrary input, so do not retain them in errors.
    let config: Config = toml::from_str(text).map_err(|_| ConfigError::Parse {
        path: path.to_path_buf(),
    })?;
    validate_at(path, &config)?;
    Ok(config)
}

/// Validate, sync a temporary file, then atomically replace the destination.
/// Refuse to replace an existing configuration that cannot be read and validated.
pub fn save(path: &Path, config: &Config) -> Result<(), ConfigError> {
    validate_at(path, config)?;
    // Re-read on every save: the file may have changed since application startup.
    // Missing destinations are allowed, but all other load failures must surface.
    load(path)?;
    let text = toml::to_string_pretty(config).map_err(|_| ConfigError::Serialize {
        path: path.to_path_buf(),
    })?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .map_err(|error| io_error(path, "create parent directories for", error))?;
    let mut temp =
        NamedTempFile::new_in(parent).map_err(|error| io_error(path, "create temporary", error))?;
    temp.write_all(text.as_bytes())
        .map_err(|error| io_error(path, "write temporary", error))?;
    temp.flush()
        .map_err(|error| io_error(path, "flush temporary", error))?;
    temp.as_file()
        .sync_all()
        .map_err(|error| io_error(path, "sync temporary", error))?;
    temp.persist(path)
        .map_err(|error| io_error(path, "atomically replace", error.error))?;
    Ok(())
}

fn validate_at(path: &Path, config: &Config) -> Result<(), ConfigError> {
    config.validate().map_err(|source| ConfigError::Validation {
        path: path.to_path_buf(),
        source: Box::new(source),
    })
}

fn io_error(path: &Path, operation: &'static str, source: io::Error) -> ConfigError {
    ConfigError::Io {
        operation,
        path: path.to_path_buf(),
        source,
    }
}
