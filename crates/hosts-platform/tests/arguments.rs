use std::path::Path;

use hosts_platform::{linux, macos, windows};

#[test]
fn macos_program_is_static_and_quotes_only_argv_values() {
    assert_eq!(
        macos::authorization_script(),
        "on run argv\n    set helperPath to item 1 of argv\n    set requestPath to item 2 of argv\n    do shell script (quoted form of helperPath & \" apply-hosts --request \" & quoted form of requestPath) with administrator privileges\nend run"
    );
    assert!(!macos::authorization_script().contains("hosts content"));
    let helper = Path::new("/Applications/Hosts O'Clock/助手");
    let request = Path::new("/tmp/Zoë O'Neil/request.json");
    let arguments = macos::osascript_arguments(helper, request);
    assert_eq!(arguments[3], helper);
    assert_eq!(arguments[4], request);
}

#[test]
fn linux_uses_a_fixed_argv_without_a_shell() {
    let helper = Path::new("/opt/Hosts Helper/助手");
    let request = Path::new("/tmp/Zoë O'Neil/request.json");
    assert_eq!(
        linux::helper_arguments(helper, request),
        [
            helper.as_os_str(),
            "apply-hosts".as_ref(),
            "--request".as_ref(),
            request.as_os_str()
        ]
    );
}

#[test]
fn windows_arguments_quote_spaces_apostrophes_and_unicode() {
    assert_eq!(
        windows::helper_parameters(Path::new(r"C:\Users\Zoë O'Neil\request.json")).unwrap(),
        r#"apply-hosts --request "C:\Users\Zoë O'Neil\request.json""#
    );
}
