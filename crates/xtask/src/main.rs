use std::{
    env, fs,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    sync::atomic::{AtomicU64, Ordering},
};

const TARGET_TRIPLES: [&str; 6] = [
    "x86_64-pc-windows-msvc",
    "aarch64-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
];

static NEXT_STAGE: AtomicU64 = AtomicU64::new(0);
static NEXT_PUBLISH: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Architecture {
    X86_64,
    Arm64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Platform {
    Windows,
    Linux,
    Macos,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Target {
    triple: &'static str,
    platform: Platform,
    architecture: Architecture,
}

impl Target {
    fn allowed() -> [&'static str; 6] {
        TARGET_TRIPLES
    }

    fn parse(value: &str) -> Result<Self, String> {
        let (platform, architecture) = match value {
            "x86_64-pc-windows-msvc" => (Platform::Windows, Architecture::X86_64),
            "aarch64-pc-windows-msvc" => (Platform::Windows, Architecture::Arm64),
            "x86_64-unknown-linux-gnu" => (Platform::Linux, Architecture::X86_64),
            "aarch64-unknown-linux-gnu" => (Platform::Linux, Architecture::Arm64),
            "x86_64-apple-darwin" => (Platform::Macos, Architecture::X86_64),
            "aarch64-apple-darwin" => (Platform::Macos, Architecture::Arm64),
            _ => {
                return Err(format!(
                    "unsupported target {value:?}; allowed targets: {}",
                    Self::allowed().join(", ")
                ));
            }
        };
        let triple = TARGET_TRIPLES
            .into_iter()
            .find(|candidate| *candidate == value)
            .expect("matched target is in allowlist");
        Ok(Self {
            triple,
            platform,
            architecture,
        })
    }

    fn triple(self) -> &'static str {
        self.triple
    }

    fn executable(self, name: &str) -> String {
        if self.platform == Platform::Windows {
            format!("{name}.exe")
        } else {
            name.to_owned()
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
enum Task {
    Helper { target: Target, release: bool },
    Stage(StageOptions),
}

#[derive(Debug, Eq, PartialEq)]
struct StageOptions {
    target: Target,
    desktop: PathBuf,
    helper: PathBuf,
    output: PathBuf,
    version: String,
    linux_depends: Option<String>,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("xtask: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let task = parse_args_from(env::args().skip(1))?;
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| "cannot resolve repository root".to_owned())?;
    match task {
        Task::Helper { target, release } => build_helper(repository, &target, release),
        Task::Stage(options) => {
            let license = repository.join("packaging/third-party/gpui-kit/LICENSE-APACHE");
            stage_payload(&options, &license)?;
            println!("{}", options.output.display());
            Ok(())
        }
    }
}

fn parse_args_from<I, S>(arguments: I) -> Result<Task, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let arguments: Vec<String> = arguments
        .into_iter()
        .map(|value| value.as_ref().to_owned())
        .collect();
    let Some(command) = arguments.first().map(String::as_str) else {
        return Err(usage());
    };
    match command {
        "helper" => parse_helper_args(&arguments[1..]),
        "stage" => parse_stage_args(&arguments[1..]),
        _ => Err(usage()),
    }
}

fn parse_helper_args(arguments: &[String]) -> Result<Task, String> {
    let mut target = None;
    let mut release = false;
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--target" if target.is_none() => {
                index += 1;
                target = Some(Target::parse(
                    arguments.get(index).ok_or_else(usage)?.as_str(),
                )?);
            }
            "--release" if !release => release = true,
            _ => return Err(usage()),
        }
        index += 1;
    }
    Ok(Task::Helper {
        target: target.ok_or_else(usage)?,
        release,
    })
}

fn parse_stage_args(arguments: &[String]) -> Result<Task, String> {
    let mut target = None;
    let mut desktop = None;
    let mut helper = None;
    let mut output = None;
    let mut version = None;
    let mut linux_depends = None;
    let mut index = 0;
    while index < arguments.len() {
        let slot = match arguments[index].as_str() {
            "--target" if target.is_none() => 0,
            "--desktop" if desktop.is_none() => 1,
            "--helper" if helper.is_none() => 2,
            "--out" if output.is_none() => 3,
            "--version" if version.is_none() => 4,
            "--linux-depends" if linux_depends.is_none() => 5,
            _ => return Err(usage()),
        };
        index += 1;
        let value = arguments.get(index).ok_or_else(usage)?.to_owned();
        match slot {
            0 => target = Some(Target::parse(&value)?),
            1 => desktop = Some(PathBuf::from(value)),
            2 => helper = Some(PathBuf::from(value)),
            3 => output = Some(PathBuf::from(value)),
            4 => version = Some(value),
            5 => linux_depends = Some(value),
            _ => unreachable!(),
        }
        index += 1;
    }
    Ok(Task::Stage(StageOptions {
        target: target.ok_or_else(usage)?,
        desktop: desktop.ok_or_else(usage)?,
        helper: helper.ok_or_else(usage)?,
        output: output.ok_or_else(usage)?,
        version: version.ok_or_else(usage)?,
        linux_depends,
    }))
}

fn build_helper(repository: &Path, target: &Target, release: bool) -> Result<(), String> {
    build_helper_with(repository, target, release, |cargo| {
        let status = cargo
            .status()
            .map_err(|error| format!("cannot launch cargo: {error}"))?;
        if !status.success() {
            return Err(format!("helper build failed with {status}"));
        }
        Ok(())
    })
}

fn build_helper_with<F>(
    repository: &Path,
    target: &Target,
    release: bool,
    launch: F,
) -> Result<(), String>
where
    F: FnOnce(&mut Command) -> Result<(), String>,
{
    let executable = target.executable("hosts-helper");
    let destination = repository
        .join("dist/bin")
        .join(target.triple())
        .join(executable);
    if path_entry_exists(&destination)? {
        return Err(format!(
            "helper destination {} already exists",
            destination.display()
        ));
    }

    let manifest = repository.join("crates/hosts-helper/Cargo.toml");
    let mut cargo = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    cargo
        .current_dir(repository)
        .arg("build")
        .arg("--locked")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--target")
        .arg(target.triple());
    if release {
        cargo.arg("--release");
    }
    launch(&mut cargo)?;

    let target_directory = env::var_os("CARGO_TARGET_DIR").map(PathBuf::from);
    let source = helper_artifact_path(repository, target, release, target_directory.as_deref());
    validate_artifact(&source, "helper", target)?;
    copy_artifact(&source, &destination)?;
    println!("{}", destination.display());
    Ok(())
}

fn helper_artifact_path(
    repository: &Path,
    target: &Target,
    release: bool,
    target_directory: Option<&Path>,
) -> PathBuf {
    let base = match target_directory {
        Some(path) if path.is_absolute() => path.to_owned(),
        Some(path) => repository.join(path),
        None => repository.join("crates/hosts-helper/target"),
    };
    base.join(target.triple())
        .join(if release { "release" } else { "debug" })
        .join(target.executable("hosts-helper"))
}

fn stage_payload(options: &StageOptions, license: &Path) -> Result<(), String> {
    validate_version(&options.version)?;
    validate_artifact(&options.desktop, "desktop", &options.target)?;
    validate_artifact(&options.helper, "helper", &options.target)?;
    validate_plain_file(license, "gpui-kit Apache license")?;
    if fs::canonicalize(&options.desktop).map_err(|error| error.to_string())?
        == fs::canonicalize(&options.helper).map_err(|error| error.to_string())?
    {
        return Err("desktop and helper artifacts must be different files".to_owned());
    }
    if options.output.exists() {
        return Err(format!(
            "stage output {} already exists; refuse to mix payloads",
            options.output.display()
        ));
    }
    if options.target.platform == Platform::Linux {
        validate_linux_depends(options.linux_depends.as_deref())?;
    }

    let parent = options
        .output
        .parent()
        .ok_or_else(|| "stage output has no parent".to_owned())?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    let temporary = parent.join(format!(
        ".my-hosts-stage-{}-{}",
        std::process::id(),
        NEXT_STAGE.fetch_add(1, Ordering::Relaxed)
    ));
    if temporary.exists() {
        return Err(format!(
            "temporary stage {} already exists",
            temporary.display()
        ));
    }
    fs::create_dir(&temporary)
        .map_err(|error| format!("cannot create {}: {error}", temporary.display()))?;
    let staged = match options.target.platform {
        Platform::Macos => stage_macos(options, license, &temporary),
        Platform::Linux => stage_linux(options, license, &temporary),
        Platform::Windows => stage_windows(options, license, &temporary),
    };
    if let Err(error) = staged {
        let _ = fs::remove_dir_all(&temporary);
        return Err(error);
    }
    fs::rename(&temporary, &options.output).map_err(|error| {
        let _ = fs::remove_dir_all(&temporary);
        format!("cannot publish stage {}: {error}", options.output.display())
    })
}

fn stage_macos(options: &StageOptions, license: &Path, root: &Path) -> Result<(), String> {
    let contents = root.join("root/Applications/My Hosts.app/Contents");
    copy_with_mode(&options.desktop, &contents.join("MacOS/my-hosts"), 0o755)?;
    copy_with_mode(
        &options.helper,
        &root.join("root/Library/PrivilegedHelperTools/com.my-hosts.hosts-helper"),
        0o755,
    )?;
    copy_with_mode(
        license,
        &contents.join("Resources/THIRD_PARTY_LICENSES/gpui-kit-Apache-2.0.txt"),
        0o644,
    )?;
    let plist = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict><key>CFBundleExecutable</key><string>my-hosts</string><key>CFBundleIdentifier</key><string>com.my-hosts.desktop</string><key>CFBundleName</key><string>My Hosts</string><key>CFBundleShortVersionString</key><string>{}</string><key>CFBundleVersion</key><string>{}</string></dict></plist>\n",
        options.version, options.version
    );
    write_with_mode(&contents.join("Info.plist"), plist.as_bytes(), 0o644)
}

fn stage_linux(options: &StageOptions, license: &Path, root: &Path) -> Result<(), String> {
    copy_with_mode(&options.desktop, &root.join("usr/bin/my-hosts"), 0o755)?;
    copy_with_mode(
        &options.helper,
        &root.join("usr/libexec/my-hosts/hosts-helper"),
        0o755,
    )?;
    copy_with_mode(
        license,
        &root.join("usr/share/doc/my-hosts/third-party/gpui-kit-Apache-2.0.txt"),
        0o644,
    )?;
    let architecture = match options.target.architecture {
        Architecture::X86_64 => "amd64",
        Architecture::Arm64 => "arm64",
    };
    let control = format!(
        "Package: my-hosts\nVersion: {}\nSection: utils\nPriority: optional\nArchitecture: {architecture}\nMaintainer: My Hosts release engineering\nDepends: {}\nDescription: Native hosts file manager\n",
        options.version,
        options.linux_depends.as_deref().expect("validated")
    );
    write_with_mode(&root.join("DEBIAN/control"), control.as_bytes(), 0o644)
}

fn stage_windows(options: &StageOptions, license: &Path, root: &Path) -> Result<(), String> {
    let application = root.join("My Hosts");
    copy_with_mode(&options.desktop, &application.join("my-hosts.exe"), 0o755)?;
    copy_with_mode(
        &options.helper,
        &application.join("hosts-helper.exe"),
        0o755,
    )?;
    copy_with_mode(
        license,
        &application.join("THIRD_PARTY_LICENSES/gpui-kit-Apache-2.0.txt"),
        0o644,
    )
}

fn validate_version(version: &str) -> Result<(), String> {
    if version.is_empty()
        || !version
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'+'))
    {
        return Err("version must contain only ASCII letters, digits, '.', '-' or '+'".to_owned());
    }
    Ok(())
}

fn validate_linux_depends(value: Option<&str>) -> Result<(), String> {
    let Some(value) = value else {
        return Err(
            "Linux staging requires --linux-depends from native dependency inspection".to_owned(),
        );
    };
    if value.trim().is_empty() || value.contains(['\n', '\r']) {
        return Err("--linux-depends must be one non-empty control field value".to_owned());
    }
    Ok(())
}

fn validate_artifact(path: &Path, label: &str, target: &Target) -> Result<(), String> {
    validate_plain_file(path, &format!("{label} artifact"))?;
    let (platform, architecture) = inspect_binary(path).map_err(|error| {
        format!(
            "cannot inspect {label} artifact {}: {error}",
            path.display()
        )
    })?;
    if platform != target.platform {
        return Err(format!(
            "{label} artifact format does not match target {}",
            target.triple()
        ));
    }
    if architecture != target.architecture {
        return Err(format!(
            "{label} artifact architecture does not match target {}",
            target.triple()
        ));
    }
    Ok(())
}

fn validate_plain_file(path: &Path, label: &str) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("missing {label} {}: {error}", path.display()))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(format!("{label} {} must be a regular file", path.display()));
    }
    Ok(())
}

fn inspect_binary(path: &Path) -> Result<(Platform, Architecture), String> {
    let mut file = fs::File::open(path).map_err(|error| error.to_string())?;
    let mut header = [0_u8; 20];
    file.read_exact(&mut header)
        .map_err(|error| format!("short binary header: {error}"))?;
    if &header[0..4] == b"\x7fELF" {
        if header[4] != 2 || header[5] != 1 {
            return Err("only little-endian 64-bit ELF payloads are supported".to_owned());
        }
        let machine = u16::from_le_bytes([header[18], header[19]]);
        let architecture = match machine {
            62 => Architecture::X86_64,
            183 => Architecture::Arm64,
            _ => return Err(format!("unsupported ELF machine {machine}")),
        };
        return Ok((Platform::Linux, architecture));
    }
    if &header[0..4] == b"\xcf\xfa\xed\xfe" {
        let cpu = u32::from_le_bytes(header[4..8].try_into().expect("four bytes"));
        let architecture = match cpu {
            0x0100_0007 => Architecture::X86_64,
            0x0100_000c => Architecture::Arm64,
            _ => return Err(format!("unsupported Mach-O CPU type {cpu:#x}")),
        };
        return Ok((Platform::Macos, architecture));
    }
    if &header[0..2] == b"MZ" {
        file.seek(SeekFrom::Start(0x3c))
            .map_err(|error| error.to_string())?;
        let mut offset = [0_u8; 4];
        file.read_exact(&mut offset)
            .map_err(|error| format!("missing PE offset: {error}"))?;
        let pe_offset = u32::from_le_bytes(offset) as u64;
        file.seek(SeekFrom::Start(pe_offset))
            .map_err(|error| error.to_string())?;
        let mut signature_and_machine = [0_u8; 6];
        file.read_exact(&mut signature_and_machine)
            .map_err(|error| format!("missing PE header: {error}"))?;
        if &signature_and_machine[0..4] != b"PE\0\0" {
            return Err("invalid PE signature".to_owned());
        }
        let machine = u16::from_le_bytes([signature_and_machine[4], signature_and_machine[5]]);
        let architecture = match machine {
            0x8664 => Architecture::X86_64,
            0xaa64 => Architecture::Arm64,
            _ => return Err(format!("unsupported PE machine {machine:#x}")),
        };
        return Ok((Platform::Windows, architecture));
    }
    Err("unrecognized executable format".to_owned())
}

fn copy_artifact(source: &Path, destination: &Path) -> Result<(), String> {
    publish_artifact_with(source, destination, |temporary| {
        preserve_executable_mode(source, temporary)
    })
}

fn publish_artifact_with<F>(source: &Path, destination: &Path, finalize: F) -> Result<(), String>
where
    F: FnOnce(&Path) -> Result<(), String>,
{
    let parent = destination
        .parent()
        .ok_or_else(|| "helper destination has no parent".to_owned())?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;

    let temporary = parent.join(format!(
        ".hosts-helper.tmp-{}-{}",
        std::process::id(),
        NEXT_PUBLISH.fetch_add(1, Ordering::Relaxed)
    ));
    publish_artifact_to_temporary(source, destination, &temporary, finalize)
}

fn publish_artifact_to_temporary<F>(
    source: &Path,
    destination: &Path,
    temporary: &Path,
    finalize: F,
) -> Result<(), String>
where
    F: FnOnce(&Path) -> Result<(), String>,
{
    if path_entry_exists(destination)? {
        return Err(format!(
            "helper destination {} already exists",
            destination.display()
        ));
    }
    let parent = destination
        .parent()
        .ok_or_else(|| "helper destination has no parent".to_owned())?;
    if temporary.parent() != Some(parent) {
        return Err("helper temporary file must be a destination sibling".to_owned());
    }
    fs::create_dir_all(parent)
        .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;

    let mut owns_temporary = false;
    let copied = (|| {
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(temporary)
            .map_err(|error| format!("cannot create {}: {error}", temporary.display()))?;
        owns_temporary = true;
        let mut input = fs::File::open(source)
            .map_err(|error| format!("cannot open helper {}: {error}", source.display()))?;
        io::copy(&mut input, &mut output).map_err(|error| {
            format!(
                "cannot copy helper from {} to {}: {error}",
                source.display(),
                temporary.display()
            )
        })?;
        output
            .sync_all()
            .map_err(|error| format!("cannot flush {}: {error}", temporary.display()))?;
        drop(output);
        finalize(temporary)
    })();
    if let Err(error) = copied {
        if owns_temporary {
            let _ = fs::remove_file(temporary);
        }
        return Err(error);
    }
    if path_entry_exists(destination)? {
        let _ = fs::remove_file(temporary);
        return Err(format!(
            "helper destination {} appeared during publish",
            destination.display()
        ));
    }
    if let Err(error) = fs::hard_link(temporary, destination) {
        let _ = fs::remove_file(temporary);
        return Err(format!(
            "cannot atomically publish helper to {}: {error}",
            destination.display()
        ));
    }
    if let Err(error) = fs::remove_file(temporary) {
        let _ = fs::remove_file(destination);
        return Err(format!(
            "cannot clean temporary helper {}: {error}",
            temporary.display()
        ));
    }
    Ok(())
}

fn path_entry_exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("cannot inspect {}: {error}", path.display())),
    }
}

fn copy_with_mode(source: &Path, destination: &Path, mode: u32) -> Result<(), String> {
    let parent = destination
        .parent()
        .ok_or_else(|| format!("{} has no parent", destination.display()))?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    fs::copy(source, destination).map_err(|error| {
        format!(
            "cannot copy {} to {}: {error}",
            source.display(),
            destination.display()
        )
    })?;
    set_mode(destination, mode)
}

fn write_with_mode(destination: &Path, bytes: &[u8], mode: u32) -> Result<(), String> {
    let parent = destination
        .parent()
        .ok_or_else(|| format!("{} has no parent", destination.display()))?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    fs::write(destination, bytes)
        .map_err(|error| format!("cannot write {}: {error}", destination.display()))?;
    set_mode(destination, mode)
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .map_err(|error| format!("cannot set {} permissions: {error}", path.display()))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> Result<(), String> {
    Ok(())
}

#[cfg(unix)]
fn preserve_executable_mode(source: &Path, destination: &Path) -> Result<(), String> {
    let permissions = fs::metadata(source)
        .map_err(|error| format!("cannot inspect {}: {error}", source.display()))?
        .permissions();
    fs::set_permissions(destination, permissions)
        .map_err(|error| format!("cannot set {} permissions: {error}", destination.display()))
}

#[cfg(not(unix))]
fn preserve_executable_mode(_source: &Path, _destination: &Path) -> Result<(), String> {
    Ok(())
}

fn usage() -> String {
    "usage:\n  cargo run --manifest-path crates/xtask/Cargo.toml -- helper --target <triple> [--release]\n  cargo run --manifest-path crates/xtask/Cargo.toml -- stage --target <triple> --desktop <path> --helper <path> --out <new-directory> --version <version> [--linux-depends <native-control-value>]".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::Cell,
        fs,
        path::{Path, PathBuf},
        sync::atomic::{AtomicU64, Ordering},
    };

    static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);

    struct Fixture {
        root: PathBuf,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let id = NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed);
            let root =
                env::temp_dir().join(format!("my-hosts-xtask-{name}-{}-{id}", std::process::id()));
            fs::create_dir(&root).unwrap();
            Self { root }
        }

        fn path(&self, name: &str) -> PathBuf {
            self.root.join(name)
        }

        fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self.path(name);
            fs::write(&path, bytes).unwrap();
            path
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.root).unwrap();
        }
    }

    #[test]
    fn target_allowlist_contains_exactly_the_six_delivery_targets() {
        let allowed = [
            "x86_64-pc-windows-msvc",
            "aarch64-pc-windows-msvc",
            "x86_64-unknown-linux-gnu",
            "aarch64-unknown-linux-gnu",
            "x86_64-apple-darwin",
            "aarch64-apple-darwin",
        ];

        assert_eq!(Target::allowed(), allowed);
        for triple in allowed {
            assert_eq!(Target::parse(triple).unwrap().triple(), triple);
        }
        assert!(Target::parse("x86_64-unknown-linux-musl").is_err());
        assert!(Target::parse("thumbv7em-none-eabihf").is_err());
    }

    #[test]
    fn argument_parser_rejects_missing_duplicate_and_unknown_values() {
        assert!(parse_args_from(["helper", "--target"]).is_err());
        assert!(
            parse_args_from([
                "helper",
                "--target",
                "aarch64-apple-darwin",
                "--target",
                "aarch64-apple-darwin"
            ])
            .is_err()
        );
        assert!(parse_args_from(["helper", "--bogus"]).is_err());
        assert!(parse_args_from(["unknown"]).is_err());
    }

    #[test]
    fn helper_artifact_path_honors_custom_target_directory() {
        let repository = Path::new("/work/my-hosts");
        let custom = Path::new("/cache/cargo-target");
        let target = Target::parse("aarch64-pc-windows-msvc").unwrap();

        assert_eq!(
            helper_artifact_path(repository, &target, true, Some(custom)),
            custom.join("aarch64-pc-windows-msvc/release/hosts-helper.exe")
        );
    }

    #[test]
    fn stage_rejects_missing_desktop_without_creating_output() {
        let fixture = Fixture::new("missing-desktop");
        let helper = fixture.write("hosts-helper", &macho(Architecture::Arm64));
        let output = fixture.path("stage");
        let options = stage_options(
            "aarch64-apple-darwin",
            fixture.path("missing"),
            helper,
            output.clone(),
        );

        let error = stage_payload(&options, &license_fixture(&fixture)).unwrap_err();

        assert!(error.contains("desktop artifact"));
        assert!(!output.exists());
    }

    #[test]
    fn stage_rejects_wrong_architecture_without_creating_output() {
        let fixture = Fixture::new("wrong-architecture");
        let desktop = fixture.write("my-hosts", &macho(Architecture::X86_64));
        let helper = fixture.write("hosts-helper", &macho(Architecture::Arm64));
        let output = fixture.path("stage");
        let options = stage_options("aarch64-apple-darwin", desktop, helper, output.clone());

        let error = stage_payload(&options, &license_fixture(&fixture)).unwrap_err();

        assert!(error.contains("desktop artifact architecture"));
        assert!(!output.exists());
    }

    #[test]
    fn macos_stage_contains_desktop_helper_metadata_and_license() {
        let fixture = Fixture::new("macos-stage");
        let desktop = fixture.write("my-hosts", &macho(Architecture::Arm64));
        let helper = fixture.write("hosts-helper", &macho(Architecture::Arm64));
        let output = fixture.path("stage");
        let options = stage_options("aarch64-apple-darwin", desktop, helper, output.clone());

        stage_payload(&options, &license_fixture(&fixture)).unwrap();

        assert!(
            output
                .join("root/Applications/My Hosts.app/Contents/MacOS/my-hosts")
                .is_file()
        );
        assert!(
            output
                .join("root/Applications/My Hosts.app/Contents/Info.plist")
                .is_file()
        );
        assert!(
            output
                .join("root/Library/PrivilegedHelperTools/com.my-hosts.hosts-helper")
                .is_file()
        );
        assert_eq!(
            fs::read_to_string(output.join("root/Applications/My Hosts.app/Contents/Resources/THIRD_PARTY_LICENSES/gpui-kit-Apache-2.0.txt")).unwrap(),
            "verified apache license\n"
        );
    }

    #[test]
    fn linux_stage_requires_native_dependency_metadata() {
        let fixture = Fixture::new("linux-depends");
        let desktop = fixture.write("my-hosts", &elf(Architecture::X86_64));
        let helper = fixture.write("hosts-helper", &elf(Architecture::X86_64));
        let output = fixture.path("stage");
        let options = stage_options("x86_64-unknown-linux-gnu", desktop, helper, output.clone());

        let error = stage_payload(&options, &license_fixture(&fixture)).unwrap_err();

        assert!(
            error.contains("--linux-depends"),
            "unexpected error: {error}"
        );
        assert!(!output.exists());
    }

    #[test]
    fn windows_stage_uses_windows_names_and_rejects_existing_output() {
        let fixture = Fixture::new("windows-stage");
        let desktop = fixture.write("my-hosts.exe", &pe(Architecture::X86_64));
        let helper = fixture.write("hosts-helper.exe", &pe(Architecture::X86_64));
        let output = fixture.path("stage");
        let options = stage_options("x86_64-pc-windows-msvc", desktop, helper, output.clone());
        let license = license_fixture(&fixture);

        stage_payload(&options, &license).unwrap();
        assert!(output.join("My Hosts/my-hosts.exe").is_file());
        assert!(output.join("My Hosts/hosts-helper.exe").is_file());
        assert!(
            output
                .join("My Hosts/THIRD_PARTY_LICENSES/gpui-kit-Apache-2.0.txt")
                .is_file()
        );

        let error = stage_payload(&options, &license).unwrap_err();
        assert!(error.contains("already exists"));
    }

    #[test]
    fn binary_inspection_fails_closed_on_truncation_fat_macho_and_bad_pe_offset() {
        let fixture = Fixture::new("malformed-binaries");
        let truncated = fixture.write("truncated", b"MZ");
        let fat_macho = fixture.write("fat-macho", b"\xca\xfe\xba\xbe0000000000000000");
        let mut bad_pe = vec![0_u8; 64];
        bad_pe[0..2].copy_from_slice(b"MZ");
        bad_pe[0x3c..0x40].copy_from_slice(&u32::MAX.to_le_bytes());
        let bad_pe = fixture.write("bad-pe", &bad_pe);

        assert!(inspect_binary(&truncated).is_err());
        assert!(inspect_binary(&fat_macho).is_err());
        assert!(inspect_binary(&bad_pe).is_err());
    }

    #[test]
    fn helper_publish_rejects_preexisting_destination_without_overwriting_it() {
        let fixture = Fixture::new("publish-existing");
        let source = fixture.write("source-helper", b"new helper");
        let destination = fixture.write("published-helper", b"existing helper");

        let error = publish_artifact_with(&source, &destination, |_| Ok(())).unwrap_err();

        assert!(error.contains("already exists"));
        assert_eq!(fs::read(destination).unwrap(), b"existing helper");
    }

    #[test]
    fn helper_publish_cleans_temporary_file_after_postcopy_failure() {
        let fixture = Fixture::new("publish-cleanup");
        let source = fixture.write("source-helper", b"helper payload");
        let output = fixture.path("output");
        let destination = output.join("hosts-helper");

        let error = publish_artifact_with(&source, &destination, |_| {
            Err("injected post-copy failure".to_owned())
        })
        .unwrap_err();

        assert_eq!(error, "injected post-copy failure");
        assert!(!destination.exists());
        assert_eq!(fs::read_dir(output).unwrap().count(), 0);
    }

    #[test]
    fn helper_build_rejects_preseeded_output_before_launching_cargo() {
        let fixture = Fixture::new("build-preflight");
        let target = Target::parse("aarch64-apple-darwin").unwrap();
        let destination = fixture
            .root
            .join("dist/bin/aarch64-apple-darwin/hosts-helper");
        fs::create_dir_all(destination.parent().unwrap()).unwrap();
        fs::write(&destination, b"stale helper").unwrap();
        let launched = Cell::new(false);

        let error = build_helper_with(&fixture.root, &target, true, |_| {
            launched.set(true);
            Err("injected build failure".to_owned())
        })
        .unwrap_err();

        assert!(error.contains("already exists"));
        assert!(!launched.get());
        assert_eq!(fs::read(destination).unwrap(), b"stale helper");
    }

    #[test]
    fn helper_publish_preserves_colliding_temporary_file_it_did_not_create() {
        let fixture = Fixture::new("publish-temp-collision");
        let source = fixture.write("source-helper", b"helper payload");
        let output = fixture.path("output");
        fs::create_dir(&output).unwrap();
        let destination = output.join("hosts-helper");
        let temporary = output.join(".preexisting-temp");
        fs::write(&temporary, b"not owned by publisher").unwrap();

        let error = publish_artifact_to_temporary(&source, &destination, &temporary, |_| Ok(()))
            .unwrap_err();

        assert!(error.contains("cannot create"));
        assert!(!destination.exists());
        assert_eq!(fs::read(temporary).unwrap(), b"not owned by publisher");
    }

    fn stage_options(
        target: &str,
        desktop: PathBuf,
        helper: PathBuf,
        output: PathBuf,
    ) -> StageOptions {
        StageOptions {
            target: Target::parse(target).unwrap(),
            desktop,
            helper,
            output,
            version: "0.1.0".to_owned(),
            linux_depends: None,
        }
    }

    fn license_fixture(fixture: &Fixture) -> PathBuf {
        fixture.write("LICENSE-APACHE", b"verified apache license\n")
    }

    fn macho(architecture: Architecture) -> Vec<u8> {
        let cpu = match architecture {
            Architecture::X86_64 => 0x0100_0007_u32,
            Architecture::Arm64 => 0x0100_000c_u32,
        };
        let mut bytes = vec![0xcf, 0xfa, 0xed, 0xfe];
        bytes.extend_from_slice(&cpu.to_le_bytes());
        bytes.resize(32, 0);
        bytes
    }

    fn elf(architecture: Architecture) -> Vec<u8> {
        let machine = match architecture {
            Architecture::X86_64 => 62_u16,
            Architecture::Arm64 => 183_u16,
        };
        let mut bytes = vec![0x7f, b'E', b'L', b'F', 2, 1];
        bytes.resize(64, 0);
        bytes[18..20].copy_from_slice(&machine.to_le_bytes());
        bytes
    }

    fn pe(architecture: Architecture) -> Vec<u8> {
        let machine = match architecture {
            Architecture::X86_64 => 0x8664_u16,
            Architecture::Arm64 => 0xaa64_u16,
        };
        let mut bytes = vec![0_u8; 0x86];
        bytes[0..2].copy_from_slice(b"MZ");
        bytes[0x3c..0x40].copy_from_slice(&(0x80_u32).to_le_bytes());
        bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
        bytes[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
        bytes
    }
}
