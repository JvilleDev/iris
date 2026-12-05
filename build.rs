fn main() {
    println!("cargo:rerun-if-changed=assets/logo/icon.ico");
    // Icono y datos de versión del .exe.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new().set_icon("assets/logo/icon.ico").compile().expect("recursos de Windows");
    }
}
