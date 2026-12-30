fn main() {
    slint_build::compile("ui/app.slint").expect("ui/app.slint should compile");

    // The icon in File Explorer and the name in Task Manager. (An Android build runs this too.)
    #[cfg(windows)]
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let icon = "../src-tauri/icons/icon.ico";
        println!("cargo:rerun-if-changed={icon}");
        winresource::WindowsResource::new()
            .set_icon(icon)
            .set("ProductName", "Ferrite Notes")
            .set("FileDescription", "Ferrite Notes")
            .set("OriginalFilename", "ferrite-notes.exe")
            .compile()
            .expect("the exe's icon should compile");
    }
}
