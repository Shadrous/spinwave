fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }

    println!("cargo::rerun-if-env-changed=QMAKE");
    println!("cargo::rerun-if-env-changed=QT_QTPATHS");
    // A Qt SDK can use @rpath install names. Cargo doesn't carry a
    // dependency's runtime search paths into the final executable.
    let qt = qtbridge_build_utils::qt_build::QtInstallation::new();
    let libs = qt.qt_paths.query("QT_INSTALL_LIBS").expect("Qt library directory");
    println!("cargo::rustc-link-arg=-Wl,-rpath,{libs}");
}
