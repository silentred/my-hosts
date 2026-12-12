#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod app;
mod current;
mod dialogs;
mod editor;
#[cfg(not(feature = "e2e"))]
mod entry;
mod language;
mod messages;
mod ordering;
#[cfg(not(feature = "e2e"))]
mod paths;
mod sidebar;
mod state;

#[cfg(not(feature = "e2e"))]
fn main() -> std::process::ExitCode {
    match entry::mode(std::env::args_os().skip(1).collect()) {
        Ok(entry::Mode::Gui) => {
            app::run();
            std::process::ExitCode::SUCCESS
        }
        Ok(entry::Mode::CheckAuthorization) => {
            let result = paths::installed_application_path()
                .map_err(|error| {
                    hosts_core::AppError::new("invalid_installation", error.to_string())
                })
                .and_then(hosts_platform::check_authorization);
            match result {
                Ok(()) => {
                    println!(
                        "Authorization and two session heartbeats passed; no hosts write requested."
                    );
                    std::process::ExitCode::SUCCESS
                }
                Err(error) => hosts_helper::report_error(&error),
            }
        }
        Ok(entry::Mode::VerifyInstallation(path)) => {
            match hosts_platform::validate_installed_application(&path) {
                Ok(_) => std::process::ExitCode::SUCCESS,
                Err(error) => hosts_helper::report_error(&error),
            }
        }
        Ok(entry::Mode::Privileged(path)) => match entry::run_privileged(&path) {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(error) => hosts_helper::report_error(&error),
        },
        Err(error) => hosts_helper::report_error(&error),
    }
}

#[cfg(feature = "e2e")]
fn main() -> std::process::ExitCode {
    let mut args = std::env::args_os().skip(1);
    let result = match (args.next(), args.next(), args.next()) {
        (Some(flag), Some(root), None) if flag == "--e2e-fixture-root" => {
            app::run_fixture(root.into())
        }
        _ => Err(hosts_core::AppError::new(
            "fixture_required",
            "e2e builds only accept --e2e-fixture-root <temporary-directory>",
        )),
    };
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => hosts_helper::report_error(&error),
    }
}
