fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    // Shared data types derive Qt roles only in this (Qt) build; the rugkit
    // shell compiles the same files without Qt.
    println!("cargo::rustc-check-cfg=cfg(spinwave_qt)");
    println!("cargo::rustc-cfg=spinwave_qt");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }

    println!("cargo::rerun-if-env-changed=QMAKE");
    // A Qt SDK can use @rpath install names. Cargo doesn't carry a
    // dependency's runtime search paths into the final executable.
    let qt = qtbridge_build_utils::qt_build::QtInstallation::new();
    let libs = qt.qt_paths.query("QT_INSTALL_LIBS").expect("Qt library directory");
    println!("cargo::rustc-link-arg=-Wl,-rpath,{libs}");
}
