use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

use std::collections::HashSet;

use crate::{AppError, Config, Pending, RecordSet, digest};

const CONFIG_VERSION: u32 = 2;
const LEGACY_CONFIG_VERSION: u32 = 1;
const CONFIG_FILE: &str = "config.json";
const ORIGINAL_HOSTS_FILE: &str = "original-hosts";
const PENDING_FILE: &str = "pending.json";
const LOCK_FILE: &str = ".store.lock";
const DEFAULT_RECORD_SET_ID: &str = "local";
pub const DEFAULT_RECORD_SET_NAME: &str = "本机配置";
const LEGACY_DEFAULT_RECORD_SET_NAME: &str = "Local";

#[derive(Debug)]
pub struct Store {
    dir: PathBuf,
    _lock: fs::File,
}

impl Store {
    pub fn open(dir: PathBuf) -> Result<Self, AppError> {
        create_private_dir(&dir)?;
        let lock = open_lock(&dir)?;
        normalize_existing_store_files(&dir)?;
        Ok(Self { dir, _lock: lock })
    }

    pub fn load(&self) -> Result<Option<Config>, AppError> {
        let Some(bytes) = self.read_optional(CONFIG_FILE)? else {
            return Ok(None);
        };
        let path = self.dir.join(CONFIG_FILE);
        let mut config = serde_json::from_slice(&bytes).map_err(|error| {
            AppError::new(
                "invalid_config",
                format!("failed to decode {}: {error}", path.display()),
            )
        })?;
        migrate_config(&mut config);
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
                id: DEFAULT_RECORD_SET_ID.to_owned(),
                name: DEFAULT_RECORD_SET_NAME.to_owned(),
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
        let mut pending: Pending = serde_json::from_slice(&bytes).map_err(|error| {
            AppError::new(
                "invalid_pending",
                format!("failed to decode {}: {error}", path.display()),
            )
        })?;
        migrate_config(&mut pending.before);
        migrate_config(&mut pending.candidate);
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
                normalize_private_path(&path, false)?;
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
                normalize_private_path(&path, false)?;
                sync_parent(&self.dir)?;
                Ok(raw_hosts.to_vec())
            }
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                safe_file_kind(&path)?;
                normalize_private_path(&path, false)?;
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
        normalize_private_path(&path, false)?;
        sync_parent(&self.dir)
    }

    fn read_optional(&self, name: &str) -> Result<Option<Vec<u8>>, AppError> {
        let path = self.dir.join(name);
        match safe_file_kind(&path)? {
            FilePresence::Missing => Ok(None),
            FilePresence::Regular => {
                normalize_private_path(&path, false)?;
                fs::read(&path)
                    .map(Some)
                    .map_err(|error| io_error("store_read_failed", &path, error))
            }
        }
    }
}

fn migrate_config(config: &mut Config) {
    if config.version == LEGACY_CONFIG_VERSION {
        if let Some(set) = config.sets.iter_mut().find(|set| {
            set.id == DEFAULT_RECORD_SET_ID && set.name == LEGACY_DEFAULT_RECORD_SET_NAME
        }) {
            set.name = DEFAULT_RECORD_SET_NAME.to_owned();
        }
        config.version = CONFIG_VERSION;
    }
}

enum FilePresence {
    Missing,
    Regular,
}

fn safe_file_kind(path: &Path) -> Result<FilePresence, AppError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() && !is_reparse_point(&metadata) => {
            Ok(FilePresence::Regular)
        }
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
    if !metadata.file_type().is_dir()
        || metadata.file_type().is_symlink()
        || is_reparse_point(&metadata)
    {
        return Err(AppError::new(
            "unsafe_store_path",
            format!("store path is not a real directory: {}", path.display()),
        ));
    }
    normalize_private_path(path, true)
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

    normalize_private_path(&path, false)?;

    file.try_lock().map_err(|error| match error {
        fs::TryLockError::WouldBlock => AppError::new(
            "store_in_use",
            format!("another application instance is using {}", dir.display()),
        ),
        fs::TryLockError::Error(error) => io_error("store_lock_failed", &path, error),
    })?;
    Ok(file)
}

fn normalize_existing_store_files(dir: &Path) -> Result<(), AppError> {
    for name in [CONFIG_FILE, PENDING_FILE, ORIGINAL_HOSTS_FILE] {
        let path = dir.join(name);
        if let FilePresence::Regular = safe_file_kind(&path)? {
            normalize_private_path(&path, false)?;
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn normalize_private_path(path: &Path, directory: bool) -> Result<(), AppError> {
    let file = crate::macos_security::open_nofollow(path, directory, false)
        .map_err(|error| io_error("store_privacy_failed", path, error))?;
    crate::macos_security::normalize_owner_only(&file, directory)
        .map_err(|error| io_error("store_privacy_failed", path, error))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn normalize_private_path(path: &Path, directory: bool) -> Result<(), AppError> {
    use std::os::unix::fs::PermissionsExt;

    let mode = if directory { 0o700 } else { 0o600 };
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .map_err(|error| io_error("store_privacy_failed", path, error))
}

#[cfg(all(test, target_os = "macos"))]
mod macos_tests {
    use std::process::Command;

    use super::*;

    fn add_acl(path: &Path, entry: &str) {
        let status = Command::new("/bin/chmod")
            .args(["+a", entry])
            .arg(path)
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    fn open_removes_inherited_and_preexisting_acls_from_all_private_boundaries() {
        let temp = tempfile::tempdir().unwrap();
        add_acl(
            temp.path(),
            "everyone allow write,file_inherit,directory_inherit",
        );
        let dir = temp.path().join("store");
        let store = Store::open(dir.clone()).unwrap();
        let config = store.initialize(b"127.0.0.1 localhost\n").unwrap();
        store
            .save_pending(&Pending {
                before: config.clone(),
                candidate: config,
                before_digest: digest(b"before"),
                target_digest: digest(b"target"),
                target_content: "127.0.0.1 localhost\n".into(),
            })
            .unwrap();
        drop(store);

        add_acl(&dir, "everyone allow add_file");
        for name in [LOCK_FILE, CONFIG_FILE, PENDING_FILE, ORIGINAL_HOSTS_FILE] {
            add_acl(&dir.join(name), "everyone allow write");
        }

        let _store = Store::open(dir.clone()).unwrap();

        let directory = crate::macos_security::open_nofollow(&dir, true, false).unwrap();
        crate::macos_security::verify_owner_only(&directory, true).unwrap();
        for name in [LOCK_FILE, CONFIG_FILE, PENDING_FILE, ORIGINAL_HOSTS_FILE] {
            let file = crate::macos_security::open_nofollow(&dir.join(name), false, false).unwrap();
            crate::macos_security::verify_owner_only(&file, false).unwrap();
        }
    }
}

#[cfg(windows)]
fn normalize_private_path(path: &Path, directory: bool) -> Result<(), AppError> {
    windows_security::set_current_user_only(path, directory)
        .map_err(|error| io_error("store_privacy_failed", path, error))
}

#[cfg(not(any(unix, windows)))]
fn normalize_private_path(path: &Path, _directory: bool) -> Result<(), AppError> {
    Err(AppError::new(
        "store_privacy_unsupported",
        format!(
            "private store permissions are unsupported on this platform: {}",
            path.display()
        ),
    ))
}

#[cfg(windows)]
fn is_reparse_point(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_reparse_point(_metadata: &fs::Metadata) -> bool {
    false
}

#[cfg(all(test, windows))]
fn validate_windows_private_path(path: &Path, directory: bool) -> io::Result<()> {
    windows_security::validate_current_user_only(path, directory)
}

#[cfg(all(test, windows))]
fn set_windows_null_dacl(path: &Path) -> io::Result<()> {
    windows_security::set_null_dacl(path)
}

#[cfg(windows)]
mod windows_security;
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

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    #[test]
    fn open_normalizes_directory_and_existing_fixed_files_to_current_user_only() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("store");
        let store = Store::open(dir.clone()).unwrap();
        let config = store.initialize(b"127.0.0.1 localhost\r\n").unwrap();
        store
            .save_pending(&Pending {
                before: config.clone(),
                candidate: config,
                before_digest: digest(b"before"),
                target_digest: digest(b"target"),
                target_content: "127.0.0.1 localhost\r\n".to_owned(),
            })
            .unwrap();
        drop(store);

        set_windows_null_dacl(&dir).unwrap();
        for name in [LOCK_FILE, CONFIG_FILE, PENDING_FILE, ORIGINAL_HOSTS_FILE] {
            set_windows_null_dacl(&dir.join(name)).unwrap();
        }

        let _store = Store::open(dir.clone()).unwrap();

        validate_windows_private_path(&dir, true).unwrap();
        for name in [LOCK_FILE, CONFIG_FILE, PENDING_FILE, ORIGINAL_HOSTS_FILE] {
            validate_windows_private_path(&dir.join(name), false).unwrap();
        }
    }
}
