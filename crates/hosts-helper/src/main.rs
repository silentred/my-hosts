use std::{env, path::PathBuf, process::ExitCode};

use hosts_core::AppError;
use hosts_helper::protocol::{HelperResult, helper_exit_code};
use hosts_helper::{production_hosts_path, protocol::read_request, replace::replace_target};

fn main() -> ExitCode {
    match run() {
        Ok(()) => {
            println!(
                "{}",
                serde_json::to_string(&HelperResult {
                    code: "ok".to_owned(),
                    message: "hosts replaced".to_owned()
                })
                .unwrap()
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!(
                "{}",
                serde_json::to_string(&HelperResult {
                    code: error.code.clone(),
                    message: error.message.clone()
                })
                .unwrap()
            );
            ExitCode::from(helper_exit_code(&error.code))
        }
    }
}

fn run() -> Result<(), AppError> {
    let arguments: Vec<_> = env::args_os().skip(1).collect();
    if arguments.len() != 3 || arguments[0] != "apply-hosts" || arguments[1] != "--request" {
        return Err(AppError::new(
            "invalid_arguments",
            "usage: hosts-helper apply-hosts --request <absolute-file>",
        ));
    }
    let request_path = PathBuf::from(&arguments[2]);
    let request = read_request(&request_path)?;
    let target = production_hosts_path()?;
    replace_target(&target, &request)
}
