fn main() {
    slint_build::compile("ui/app.slint").expect("ui");
    // The icon and the name in the properties of the file. Needs the resource compiler of Windows.
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=icons/icon.ico");
        let mut res = tauri_winres::WindowsResource::new();
        res.set_icon("icons/icon.ico");
        res.set("ProductName", "Lunar Light Music");
        res.set("FileDescription", "Lunar Light Music");
        res.compile().expect("resources");
    }
}
