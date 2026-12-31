fn main() {
    // What the app tells Windows about itself. See the file for why it is not the usual one.
    let windows = tauri_build::WindowsAttributes::new().app_manifest(include_str!("app.manifest"));
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows)).expect("MMWallpaper could not be prepared for building");
    println!("cargo:rerun-if-changed=app.manifest");
}
