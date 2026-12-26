fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=icons");
    embed_resource::compile("app.rc", embed_resource::NONE).manifest_required().unwrap();
    // Optional graphics DLLs, absent on some WinPE and Server Core images: loaded on first use so the other tools still start.
    // mfplay.dll is not linked at all: player.rs looks up MFPCreateMediaPlayer when the player opens.
    for dll in ["d2d1", "dwrite"] {
        println!("cargo:rustc-link-arg=/DELAYLOAD:{dll}.dll");
    }
    println!("cargo:rustc-link-arg=delayimp.lib");
}
