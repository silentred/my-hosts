use std::{env, path::PathBuf, process::ExitCode};

use hosts_core::AppError;
use hosts_helper::{production_hosts_path, protocol::read_request, replace::replace_target};
use serde::Serialize;

#[derive(Serialize)]
struct ResultMessage<'a> {
    code: &'a str,
    message: &'a str,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => {
            println!(
                "{}",
                serde_json::to_string(&ResultMessage {
                    code: "ok",
                    message: "hosts replaced"
                })
                .unwrap()
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!(
                "{}",
                serde_json::to_string(&ResultMessage {
                    code: &error.code,
                    message: &error.message
                })
                .unwrap()
            );
            ExitCode::FAILURE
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
