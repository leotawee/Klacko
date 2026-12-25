//! Embeds windows/thock.ico as icon resource 1. The exe must not carry a version resource: wixl writes
//! no file version into the MSI, so Windows Installer would take the installed, versioned exe for the
//! newer one, skip the new file and delete the old one on every update (tools/check-msi.sh checks).

use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=../../windows/thock.rc");
    println!("cargo:rerun-if-changed=../../windows/thock.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = std::env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    let object = Path::new(&out).join("icon.o");
    let status = Command::new("x86_64-w64-mingw32-windres")
        .current_dir("../../windows")
        .arg("thock.rc")
        .arg(&object)
        .status()
        .expect("x86_64-w64-mingw32-windres is missing (brew install mingw-w64)");
    assert!(status.success(), "embedding windows/thock.rc failed");
    println!("cargo:rustc-link-arg-bins={}", object.display());
}
