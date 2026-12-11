use std::{env, path::PathBuf, process::ExitCode};

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let path = args.next().map(PathBuf::from);
    let Some(path) = path.filter(|p| p.is_absolute() && args.next().is_none()) else {
        return hosts_helper::report_error(&hosts_core::AppError::new(
            "invalid_arguments",
            "expected a single absolute session bootstrap path",
        ));
    };
    match hosts_helper::session::run_session(&path) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => hosts_helper::report_error(&error),
    }
}
