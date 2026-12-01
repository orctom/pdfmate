fn main() {
    // Embed the application icon into the Windows executable (resources).
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let icon = "assets/icon.ico";
        if std::path::Path::new(icon).exists() {
            winresource::WindowsResource::new()
                .set_icon(icon)
                .compile()
                .expect("failed to embed Windows icon resource");
        } else {
            println!(
                "cargo:warning=assets/icon.ico not found; building without an embedded icon \
                 (run scripts/make_icon_assets.py to generate it)"
            );
        }
    }
}
