fn main() {
    #[cfg(windows)]
    {
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("branding/kit/autosupporter.ico");
            if let Err(e) = res.compile() {
                println!("cargo:warning=Failed to embed Windows icon: {e}");
            }
        }
    }
    println!("cargo:rerun-if-changed=branding/kit/autosupporter.ico");
}
