// Build script: on Windows, compile an application manifest (requests administrator —
// SafeHarbor needs it for VSS, other users' profiles and protected locations) and the
// app icon into the executable.

fn main() {
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        // The requireAdministrator manifest makes Windows demand elevation to launch the exe,
        // which also blocks the test harness. Embed it only in release builds (the shipped
        // binary); debug/test builds run un-elevated and simply skip admin-only features.
        let release = std::env::var("PROFILE").as_deref() == Ok("release");
        if release {
            res.set_manifest_file("assets/safeharbor.manifest");
        }
        if std::path::Path::new("assets/safeharbor.ico").exists() {
            res.set_icon("assets/safeharbor.ico");
        }
        res.set("FileDescription", "SafeHarbor");
        res.set("ProductName", "SafeHarbor");
        res.set("CompanyName", "flyingpengz");
        res.set("LegalCopyright", "SafeHarbor contributors - MIT License");
        res.set("OriginalFilename", "safeharbor.exe");
        if let Err(e) = res.compile() {
            println!("cargo:warning=winresource failed: {e}");
        }
    }
    println!("cargo:rerun-if-changed=assets/safeharbor.manifest");
    println!("cargo:rerun-if-changed=assets/safeharbor.ico");
}
