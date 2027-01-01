//! Windows: the icon (GPUI looks for number 1) and the version shown in the file's properties. The manifest (per-monitor
//! DPI, Common Controls 6) comes from GPUI; a second one does not link.
use std::path::{Path, PathBuf};

fn script(dir: &Path, version: &str) -> String {
    let file = |p: &str| dir.join(p).to_string_lossy().replace('\\', "\\\\");
    let numbers = version.split(['.', '-', '+']).take(3).collect::<Vec<_>>().join(",");
    format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers},0
PRODUCTVERSION {numbers},0
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "TextMason"
      VALUE "FileDescription", "TextMason"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "textmason"
      VALUE "LegalCopyright", "Copyright (c) 2026 TextMason"
      VALUE "OriginalFilename", "textmason.exe"
      VALUE "ProductName", "TextMason"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = file("../src-tauri/icons/icon.ico"),
    )
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../src-tauri/icons/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let var = |k: &str| std::env::var(k).expect("cargo sets this for build scripts");
    let rc = PathBuf::from(var("OUT_DIR")).join("textmason.rc");
    std::fs::write(&rc, script(Path::new(&var("CARGO_MANIFEST_DIR")), &var("CARGO_PKG_VERSION"))).expect("write the resource script");
    // the test programs too: they contain rfd, which cannot be loaded without the manifest
    embed_resource::compile_for_everything(rc, embed_resource::NONE).manifest_required().expect("compile the Windows resources");
}
