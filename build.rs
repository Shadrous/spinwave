//! On Windows, gives the programs their icon (resource 1, which rugkit also
//! uses for the window) and version details. Nothing to do elsewhere.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=packaging/windows/spinwave.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon_with_id("packaging/windows/spinwave.ico", "1")
        .set("ProductName", "Spinwave")
        .set("FileDescription", "Spinwave")
        .compile()
        .expect("Windows resources");
}
