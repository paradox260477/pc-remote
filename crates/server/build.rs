//! Embeds Windows resources into the executable: the Common-Controls 6
//! manifest `native-windows-gui` needs, the application icon and the version
//! block shown in Explorer's properties page.

use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let manifest = manifest_dir.join("pc-remote-server.manifest");
    let icon = manifest_dir.join("../../assets/pc-remote.ico");

    println!("cargo:rerun-if-changed=pc-remote-server.manifest");
    println!("cargo:rerun-if-changed=../../assets/pc-remote.ico");
    println!("cargo:rerun-if-changed=build.rs");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let mut resource = winresource::WindowsResource::new();
    resource.set_icon(&icon.to_string_lossy());
    // Without this manifest Windows loads comctl32 5.82, which lacks
    // GetWindowSubclass, and the process dies with STATUS_ENTRYPOINT_NOT_FOUND.
    resource.set_manifest_file(&manifest.to_string_lossy());
    resource.set("FileDescription", "PC Remote server");
    resource.set("ProductName", "PC Remote");
    resource.set("LegalCopyright", "MIT license");

    if let Err(err) = resource.compile() {
        // A missing resource compiler must not make the crate unbuildable.
        println!("cargo:warning=Windows resources not embedded: {err}");
    }
}
