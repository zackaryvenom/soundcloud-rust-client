fn main() {
    println!("cargo:rerun-if-changed=assets/zcloud.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let mut resources = winres::WindowsResource::new();
    resources.set_icon("assets/zcloud.ico");
    resources
        .compile()
        .expect("Failed to embed the zCloud application icon");
}
