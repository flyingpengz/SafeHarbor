// Embeds the sailboat icon and version info into safeharbor.exe, so Explorer,
// the taskbar and the desktop shortcut show the logo instead of a blank exe.
fn main() {
    println!("cargo:rerun-if-changed=assets/safeharbor.ico");
    // Graphics and desktop extras that a rescue disk (Windows PE) may not have. Loading them only
    // when they're first used lets SafeHarbor start without them (see the hook in soft.rs).
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        for dll in ["dxgi", "opengl32", "dwrite", "dwmapi", "uxtheme", "uiautomationcore"] {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{dll}.dll");
        }
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
    #[cfg(windows)]
    {
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("assets/safeharbor.ico");
            res.set("FileDescription", "SafeHarbor");
            res.set("ProductName", "SafeHarbor");
            res.compile().expect("could not embed the icon (is the Windows SDK installed with the VS Build Tools?)");
        }
    }
}
