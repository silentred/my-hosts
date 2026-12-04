use std::{
    env, fs,
    path::Path,
    process::{Command, ExitCode},
};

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
    let mut arguments = env::args().skip(1);
    if arguments.next().as_deref() != Some("helper") {
        return Err(usage());
    }
    let mut target = None;
    let mut release = false;
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--target" => {
                target = Some(arguments.next().ok_or_else(usage)?);
            }
            "--release" => release = true,
            _ => return Err(usage()),
        }
    }
    let target = target.ok_or_else(usage)?;

    let repository = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| "cannot resolve repository root".to_owned())?;
    let manifest = repository.join("crates/hosts-helper/Cargo.toml");
    let mut cargo = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    cargo
        .arg("build")
        .arg("--locked")
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--target")
        .arg(&target);
    if release {
        cargo.arg("--release");
    }
    let status = cargo
        .status()
        .map_err(|error| format!("cannot launch cargo: {error}"))?;
    if !status.success() {
        return Err(format!("helper build failed with {status}"));
    }

    let profile = if release { "release" } else { "debug" };
    let executable = if target.contains("windows") {
        "hosts-helper.exe"
    } else {
        "hosts-helper"
    };
    let source = repository
        .join("crates/hosts-helper/target")
        .join(&target)
        .join(profile)
        .join(executable);
    let destination = repository.join("dist/bin").join(&target).join(executable);
    copy_artifact(&source, &destination)?;
    println!("{}", destination.display());
    Ok(())
}

fn copy_artifact(source: &Path, destination: &Path) -> Result<(), String> {
    let parent = destination
        .parent()
        .ok_or_else(|| "helper destination has no parent".to_owned())?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    fs::copy(source, destination).map_err(|error| {
        format!(
            "cannot copy helper from {} to {}: {error}",
            source.display(),
            destination.display()
        )
    })?;
    preserve_executable_mode(source, destination)?;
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
    "usage: cargo run --manifest-path crates/xtask/Cargo.toml -- helper --target <triple> [--release]".to_owned()
}
