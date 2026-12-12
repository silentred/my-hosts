fn main() {
    println!("cargo:rerun-if-changed=resources/windows/MyHosts.ico");
    println!("cargo:rerun-if-changed=resources/windows/MyHosts.rc");

    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        embed_resource::compile(
            "resources/windows/MyHosts.rc",
            embed_resource::ParamsIncludeDirs(["resources/windows"]),
        )
        .manifest_required()
        .expect("failed to embed the Windows application icon");
    }
}
