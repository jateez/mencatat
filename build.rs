// Embeds the app icon (resource id 1, which GPUI loads for the window and
// taskbar) and version info into the Windows executable.
fn main() {
    println!("cargo:rerun-if-changed=assets/mencatat.ico");
    println!("cargo:rerun-if-changed=build.rs");

    // Release builds carry no PDB: otherwise the linker writes mencatat.pdb next
    // to the exe and embeds its full build path (which includes the user name).
    if std::env::var("PROFILE").as_deref() == Ok("release")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo:rustc-link-arg-bins=/DEBUG:NONE");
    }

    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::path::Path::new("assets/mencatat.ico").exists()
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/mencatat.ico")
            .set("ProductName", "Mencatat")
            .set(
                "FileDescription",
                "Mencatat — minimalist vim-motion text editor",
            );
        if let Err(e) = res.compile() {
            println!("cargo:warning=could not embed icon: {e}");
        }
    }
}
