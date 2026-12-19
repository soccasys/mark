fn main() {
    println!("cargo:rerun-if-changed=assets/icons/mark.rc");
    println!("cargo:rerun-if-changed=assets/icons/mark.ico");

    #[cfg(target_os = "windows")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/icons/mark.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("failed to compile Windows icon resource");
    }
}
