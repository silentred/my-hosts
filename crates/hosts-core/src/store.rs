use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

use std::collections::HashSet;

use crate::{AppError, Config, Pending, RecordSet, digest};

const CONFIG_VERSION: u32 = 1;
const CONFIG_FILE: &str = "config.json";
const ORIGINAL_HOSTS_FILE: &str = "original-hosts";
const PENDING_FILE: &str = "pending.json";
const LOCK_FILE: &str = ".store.lock";

#[derive(Debug)]
pub struct Store {
    dir: PathBuf,
    _lock: fs::File,
}

impl Store {
    pub fn open(dir: PathBuf) -> Result<Self, AppError> {
        create_private_dir(&dir)?;
        let lock = open_lock(&dir)?;
        Ok(Self { dir, _lock: lock })
    }

    pub fn load(&self) -> Result<Option<Config>, AppError> {
        let Some(bytes) = self.read_optional(CONFIG_FILE)? else {
            return Ok(None);
        };
        let path = self.dir.join(CONFIG_FILE);
        let config = serde_json::from_slice(&bytes).map_err(|error| {
            AppError::new(
                "invalid_config",
                format!("failed to decode {}: {error}", path.display()),
            )
        })?;
        validate_config(&config)?;
        Ok(Some(config))
    }

    pub fn initialize(&self, raw_hosts: &[u8]) -> Result<Config, AppError> {
        if let Some(config) = self.load()? {
            return Ok(config);
        }

        let backup = self.ensure_original_backup(raw_hosts)?;
        let content = String::from_utf8(backup.clone()).map_err(|error| {
            AppError::new(
                "invalid_hosts_encoding",
                format!("original hosts content is not UTF-8: {error}"),
            )
        })?;
        let config = Config {
            version: CONFIG_VERSION,
            revision: 0,
            sets: vec![RecordSet {
                id: "local".to_owned(),
                name: "Local".to_owned(),
                content,
                enabled: true,
            }],
            applied_digest: digest(&backup),
        };
        self.write_json(CONFIG_FILE, &config)?;
        Ok(config)
    }

    pub fn save(&self, config: &Config) -> Result<(), AppError> {
        validate_config(config)?;
        self.write_json(CONFIG_FILE, config)
    }

    pub fn save_pending(&self, pending: &Pending) -> Result<(), AppError> {
        validate_config(&pending.before)?;
        validate_config(&pending.candidate)?;
        self.write_json(PENDING_FILE, pending)
    }

    pub fn load_pending(&self) -> Result<Option<Pending>, AppError> {
        let Some(bytes) = self.read_optional(PENDING_FILE)? else {
            return Ok(None);
        };
        let path = self.dir.join(PENDING_FILE);
        let pending: Pending = serde_json::from_slice(&bytes).map_err(|error| {
            AppError::new(
                "invalid_pending",
                format!("failed to decode {}: {error}", path.display()),
            )
        })?;
        validate_config(&pending.before)?;
        validate_config(&pending.candidate)?;
        Ok(Some(pending))
    }

    pub fn clear_pending(&self) -> Result<(), AppError> {
        let path = self.dir.join(PENDING_FILE);
        match safe_file_kind(&path)? {
            FilePresence::Missing => Ok(()),
            FilePresence::Regular => {
                fs::remove_file(&path)
                    .map_err(|error| io_error("store_write_failed", &path, error))?;
                sync_parent(&self.dir)
            }
        }
    }

    fn ensure_original_backup(&self, raw_hosts: &[u8]) -> Result<Vec<u8>, AppError> {
        let path = self.dir.join(ORIGINAL_HOSTS_FILE);
        match safe_file_kind(&path)? {
            FilePresence::Regular => {
                return fs::read(&path)
                    .map_err(|error| io_error("store_read_failed", &path, error));
            }
            FilePresence::Missing => {}
        }

        let mut staged = tempfile::NamedTempFile::new_in(&self.dir)
            .map_err(|error| io_error("store_write_failed", &path, error))?;
        staged
            .write_all(raw_hosts)
            .map_err(|error| io_error("store_write_failed", &path, error))?;
        staged
            .as_file()
            .sync_all()
            .map_err(|error| io_error("store_sync_failed", &path, error))?;

        match staged.persist_noclobber(&path) {
            Ok(file) => {
                file.sync_all()
                    .map_err(|error| io_error("store_sync_failed", &path, error))?;
                sync_parent(&self.dir)?;
                Ok(raw_hosts.to_vec())
            }
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                safe_file_kind(&path)?;
                fs::read(&path).map_err(|error| io_error("store_read_failed", &path, error))
            }
            Err(error) => Err(io_error("store_write_failed", &path, error.error)),
        }
    }

    fn write_json<T: serde::Serialize>(&self, name: &str, value: &T) -> Result<(), AppError> {
        let path = self.dir.join(name);
        safe_file_kind(&path)?;
        let bytes = serde_json::to_vec_pretty(value).map_err(|error| {
            AppError::new(
                "store_serialize_failed",
                format!("failed to serialize {}: {error}", path.display()),
            )
        })?;
        let mut staged = tempfile::NamedTempFile::new_in(&self.dir)
            .map_err(|error| io_error("store_write_failed", &path, error))?;
        staged
            .write_all(&bytes)
            .map_err(|error| io_error("store_write_failed", &path, error))?;
        staged
            .as_file()
            .sync_all()
            .map_err(|error| io_error("store_sync_failed", &path, error))?;
        let file = staged
            .persist(&path)
            .map_err(|error| io_error("store_write_failed", &path, error.error))?;
        file.sync_all()
            .map_err(|error| io_error("store_sync_failed", &path, error))?;
        sync_parent(&self.dir)
    }

    fn read_optional(&self, name: &str) -> Result<Option<Vec<u8>>, AppError> {
        let path = self.dir.join(name);
        match safe_file_kind(&path)? {
            FilePresence::Missing => Ok(None),
            FilePresence::Regular => fs::read(&path)
                .map(Some)
                .map_err(|error| io_error("store_read_failed", &path, error)),
        }
    }
}

enum FilePresence {
    Missing,
    Regular,
}

fn safe_file_kind(path: &Path) -> Result<FilePresence, AppError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() => Ok(FilePresence::Regular),
        Ok(_) => Err(AppError::new(
            "unsafe_store_path",
            format!("store data path is not a regular file: {}", path.display()),
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(FilePresence::Missing),
        Err(error) => Err(io_error("store_read_failed", path, error)),
    }
}

fn validate_config(config: &Config) -> Result<(), AppError> {
    if config.version != CONFIG_VERSION {
        return Err(AppError::new(
            "unsupported_config_version",
            format!(
                "unsupported config version {}; expected {CONFIG_VERSION}",
                config.version
            ),
        ));
    }

    let mut ids = HashSet::with_capacity(config.sets.len());
    for set in &config.sets {
        if set.id.is_empty() {
            return Err(AppError::new(
                "invalid_config_id",
                "record set IDs must not be empty",
            ));
        }
        if !ids.insert(set.id.as_str()) {
            return Err(AppError::new(
                "duplicate_config_id",
                format!("record set ID appears more than once: {}", set.id),
            ));
        }
    }
    Ok(())
}

fn create_private_dir(path: &Path) -> Result<(), AppError> {
    fs::create_dir_all(path).map_err(|error| io_error("store_open_failed", path, error))?;
    let metadata =
        fs::symlink_metadata(path).map_err(|error| io_error("store_open_failed", path, error))?;
    if !metadata.file_type().is_dir() || metadata.file_type().is_symlink() {
        return Err(AppError::new(
            "unsafe_store_path",
            format!("store path is not a real directory: {}", path.display()),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .map_err(|error| io_error("store_open_failed", path, error))?;
    }
    Ok(())
}

fn open_lock(dir: &Path) -> Result<fs::File, AppError> {
    let path = dir.join(LOCK_FILE);
    let file = loop {
        match safe_file_kind(&path)? {
            FilePresence::Regular => {
                break OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&path)
                    .map_err(|error| io_error("store_lock_failed", &path, error))?;
            }
            FilePresence::Missing => {
                let mut options = OpenOptions::new();
                options.read(true).write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.mode(0o600);
                }
                match options.open(&path) {
                    Ok(file) => break file,
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(error) => return Err(io_error("store_lock_failed", &path, error)),
                }
            }
        }
    };

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|error| io_error("store_lock_failed", &path, error))?;
    }

    file.try_lock().map_err(|error| match error {
        fs::TryLockError::WouldBlock => AppError::new(
            "store_in_use",
            format!("another application instance is using {}", dir.display()),
        ),
        fs::TryLockError::Error(error) => io_error("store_lock_failed", &path, error),
    })?;
    Ok(file)
}

#[cfg(unix)]
fn sync_parent(path: &Path) -> Result<(), AppError> {
    fs::File::open(path)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| io_error("store_sync_failed", path, error))
}

#[cfg(not(unix))]
fn sync_parent(_path: &Path) -> Result<(), AppError> {
    Ok(())
}

fn io_error(code: &str, path: &Path, error: io::Error) -> AppError {
    AppError::new(code, format!("{}: {error}", path.display()))
}
