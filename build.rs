// Embeds the sailboat icon and version info into safeharbor.exe, so Explorer,
// the taskbar and the desktop shortcut show the logo instead of a blank exe.
fn main() {
    println!("cargo:rerun-if-changed=assets/safeharbor.ico");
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
