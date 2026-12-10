use std::{
    collections::HashMap,
    env,
    ffi::OsString,
    io,
    path::{Path, PathBuf},
};

const APP_NAME: &str = "My Hosts";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Platform {
    Macos,
    Linux,
    Windows,
}

impl Platform {
    fn current() -> io::Result<Self> {
        if cfg!(target_os = "macos") {
            Ok(Self::Macos)
        } else if cfg!(target_os = "linux") {
            Ok(Self::Linux)
        } else if cfg!(target_os = "windows") {
            Ok(Self::Windows)
        } else {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "My Hosts supports macOS, Linux, and Windows",
            ))
        }
    }
}

pub(crate) fn app_data_dir() -> io::Result<PathBuf> {
    app_data_dir_for(Platform::current()?, &env::vars_os().collect())
}

pub(crate) fn installed_application_path() -> io::Result<PathBuf> {
    helper_path_for(Platform::current()?, &env::vars_os().collect())
}

fn app_data_dir_for(platform: Platform, vars: &HashMap<OsString, OsString>) -> io::Result<PathBuf> {
    match platform {
        Platform::Macos => required_absolute(vars, "HOME", platform).map(|home| {
            home.join("Library")
                .join("Application Support")
                .join(APP_NAME)
        }),
        Platform::Linux => {
            if let Some(data_home) = absolute(vars, "XDG_DATA_HOME", platform) {
                Ok(data_home.join("my-hosts"))
            } else {
                required_absolute(vars, "HOME", platform)
                    .map(|home| home.join(".local/share/my-hosts"))
            }
        }
        Platform::Windows => {
            required_absolute(vars, "LOCALAPPDATA", platform).map(|root| root.join(APP_NAME))
        }
    }
}

fn helper_path_for(platform: Platform, vars: &HashMap<OsString, OsString>) -> io::Result<PathBuf> {
    match platform {
        Platform::Macos => Ok(PathBuf::from(
            "/Library/Application Support/My Hosts/My Hosts.app/Contents/MacOS/my-hosts",
        )),
        Platform::Linux => Ok(PathBuf::from("/usr/bin/my-hosts")),
        Platform::Windows => required_absolute(vars, "ProgramFiles", platform)
            .map(|root| root.join("My Hosts/my-hosts.exe")),
    }
}

fn nonempty(vars: &HashMap<OsString, OsString>, key: &str) -> Option<PathBuf> {
    vars.get(&OsString::from(key))
        .filter(|value| !value.is_empty())
        .map(Path::new)
        .map(Path::to_path_buf)
}

fn absolute(vars: &HashMap<OsString, OsString>, key: &str, platform: Platform) -> Option<PathBuf> {
    let value = nonempty(vars, key)?;
    let is_absolute = match platform {
        Platform::Macos | Platform::Linux => value.is_absolute(),
        Platform::Windows => {
            let text = value.as_os_str().to_string_lossy();
            let bytes = text.as_bytes();
            text.starts_with(r"\\")
                || (bytes.len() >= 3
                    && bytes[1] == b':'
                    && matches!(bytes[2], b'\\' | b'/')
                    && bytes[0].is_ascii_alphabetic())
        }
    };
    is_absolute.then_some(value)
}

fn required_absolute(
    vars: &HashMap<OsString, OsString>,
    key: &str,
    platform: Platform,
) -> io::Result<PathBuf> {
    absolute(vars, key, platform).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("required environment variable {key} is missing or not absolute"),
        )
    })
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, ffi::OsString, path::PathBuf};

    use super::{Platform, app_data_dir_for, helper_path_for};

    fn vars(entries: &[(&str, &str)]) -> HashMap<OsString, OsString> {
        entries
            .iter()
            .map(|(key, value)| (OsString::from(key), OsString::from(value)))
            .collect()
    }

    #[test]
    fn app_data_paths_follow_each_native_convention() {
        assert_eq!(
            app_data_dir_for(Platform::Macos, &vars(&[("HOME", "/Users/alice")]),).unwrap(),
            PathBuf::from("/Users/alice/Library/Application Support/My Hosts")
        );
        assert_eq!(
            app_data_dir_for(
                Platform::Linux,
                &vars(&[("XDG_DATA_HOME", "/data/alice"), ("HOME", "/home/alice")]),
            )
            .unwrap(),
            PathBuf::from("/data/alice/my-hosts")
        );
        assert_eq!(
            app_data_dir_for(Platform::Linux, &vars(&[("HOME", "/home/alice")])).unwrap(),
            PathBuf::from("/home/alice/.local/share/my-hosts")
        );
        assert_eq!(
            app_data_dir_for(
                Platform::Windows,
                &vars(&[("LOCALAPPDATA", r"C:\Users\Alice\AppData\Local")]),
            )
            .unwrap(),
            PathBuf::from(r"C:\Users\Alice\AppData\Local").join("My Hosts")
        );
    }

    #[test]
    fn missing_required_app_data_environment_is_an_error() {
        assert!(app_data_dir_for(Platform::Macos, &HashMap::new()).is_err());
        assert!(app_data_dir_for(Platform::Linux, &HashMap::new()).is_err());
        assert!(app_data_dir_for(Platform::Windows, &HashMap::new()).is_err());
    }

    #[test]
    fn relative_environment_paths_never_anchor_storage_in_the_working_directory() {
        assert!(app_data_dir_for(Platform::Macos, &vars(&[("HOME", "relative/home")])).is_err());
        assert_eq!(
            app_data_dir_for(
                Platform::Linux,
                &vars(&[("XDG_DATA_HOME", "relative/data"), ("HOME", "/home/alice")]),
            )
            .unwrap(),
            PathBuf::from("/home/alice/.local/share/my-hosts")
        );
        assert!(
            app_data_dir_for(
                Platform::Windows,
                &vars(&[("LOCALAPPDATA", r"Users\Alice\AppData\Local")]),
            )
            .is_err()
        );
        assert!(
            helper_path_for(
                Platform::Windows,
                &vars(&[("ProgramFiles", "Program Files")])
            )
            .is_err()
        );
    }

    #[test]
    fn privileged_mode_uses_the_protected_main_executable() {
        assert_eq!(
            helper_path_for(Platform::Macos, &HashMap::new()).unwrap(),
            PathBuf::from(
                "/Library/Application Support/My Hosts/My Hosts.app/Contents/MacOS/my-hosts"
            )
        );
        assert_eq!(
            helper_path_for(Platform::Linux, &HashMap::new()).unwrap(),
            PathBuf::from("/usr/bin/my-hosts")
        );
        assert_eq!(
            helper_path_for(
                Platform::Windows,
                &vars(&[("ProgramFiles", r"C:\Program Files")]),
            )
            .unwrap(),
            PathBuf::from(r"C:\Program Files").join("My Hosts/my-hosts.exe")
        );
        assert!(helper_path_for(Platform::Windows, &HashMap::new()).is_err());
    }
}
