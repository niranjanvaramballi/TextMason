//! The installers. Names, identifiers and texts are those of version 0.3.0 (src-tauri/tauri.conf.json): an installer is
//! only an upgrade of what users have if they stay as they are.
#![allow(deprecated)] // icon_path: the pinned packager needs it for the .msi
use crate::{build, check, portable, root, Result};
use std::collections::HashMap;
use std::path::Path;
use tauri_bundler::bundle::*;
use tauri_utils::config::WebviewInstallMode;
use uuid::{uuid, Uuid};

const PRODUCT: &str = "TextMason";
/// Also the name of the program in /usr/bin and of the .exe.
const PROGRAM: &str = "textmason";
const IDENTIFIER: &str = "com.textmason.app";
/// Windows Installer replaces an installed version only if it has this code; Tauri derived it from the product name.
const UPGRADE_CODE: Uuid = uuid!("2B8079E2-C6A3-5259-86DC-1EADAEDA9D5B");

/// Linked: C library, libgcc, X11 and keyboard libraries. Loaded at run time: Vulkan loader and Wayland client.
fn deb_depends(glibc: &str) -> Vec<String> {
    let mut d = vec![format!("libc6 (>= {glibc})")];
    d.extend(["libgcc-s1", "libxcb1", "libxkbcommon0", "libxkbcommon-x11-0", "libwayland-client0", "libvulkan1"].map(String::from));
    d
}

fn rpm_depends(glibc: &str) -> Vec<String> {
    let mut d = vec![format!("libc.so.6(GLIBC_{glibc})(64bit)")];
    d.extend(["libgcc_s.so.1", "libxcb.so.1", "libxkbcommon.so.0", "libxkbcommon-x11.so.0", "libwayland-client.so.0", "libvulkan.so.1"].map(|l| format!("{l}()(64bit)")));
    d
}

fn settings(target: &str, out: &Path, version: &str, glibc: &str) -> Result<Settings> {
    let file = |p: &str| root().join(p);
    let types = if target.contains("windows") {
        vec![PackageType::Nsis, PackageType::WindowsMsi]
    } else if target.contains("apple") {
        vec![PackageType::Dmg]
    } else {
        vec![PackageType::Deb, PackageType::Rpm]
    };
    let icons = ["32x32.png", "128x128.png", "128x128@2x.png", "icon.icns", "icon.ico"].map(|i| file("src-tauri/icons").join(i).to_string_lossy().into_owned());
    // without a certificate, sign ad hoc: macOS calls a downloaded app with no signature "damaged"
    let identity = std::env::var("APPLE_SIGNING_IDENTITY").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "-".into());
    let bundle = BundleSettings {
        identifier: Some(IDENTIFIER.into()),
        publisher: Some(PRODUCT.into()),
        icon: Some(icons.into()),
        copyright: Some("Copyright © 2026 TextMason".into()),
        license: Some("MIT".into()),
        license_file: Some(file("LICENSE")),
        category: Some(AppCategory::DeveloperTool),
        short_description: Some("Shape Your Text. Your Way.".into()),
        long_description: Some("TextMason is a fast, privacy-first text and code editor.".into()),
        deb: DebianSettings {
            depends: Some(deb_depends(glibc)),
            // a driver for Vulkan or, without one, OpenGL; the desktop's file dialogs; opening links
            recommends: Some(["mesa-vulkan-drivers | vulkan-icd", "libegl1", "xdg-desktop-portal", "xdg-utils"].map(String::from).into()),
            files: HashMap::from([("/usr/share/doc/text-mason/copyright".into(), file("LICENSE"))]),
            ..Default::default()
        },
        rpm: RpmSettings {
            depends: Some(rpm_depends(glibc)),
            recommends: Some(["mesa-vulkan-drivers", "libEGL.so.1()(64bit)", "xdg-desktop-portal", "xdg-utils"].map(String::from).into()),
            release: "1".into(),
            files: HashMap::from([("/usr/share/licenses/text-mason/LICENSE".into(), file("LICENSE"))]),
            ..Default::default()
        },
        dmg: DmgSettings {
            background: None,
            window_position: None,
            window_size: Size { width: 660, height: 400 },
            app_position: Position { x: 180, y: 170 },
            application_folder_position: Position { x: 480, y: 170 },
        },
        macos: MacOsSettings { minimum_system_version: Some(build::MIN_MACOS.into()), signing_identity: Some(identity), hardened_runtime: true, ..Default::default() },
        windows: WindowsSettings {
            // for this user account only, without administrator rights
            nsis: Some(NsisSettings::default()),
            wix: Some(WixSettings { upgrade_code: Some(UPGRADE_CODE), ..Default::default() }),
            webview_install_mode: WebviewInstallMode::Skip,
            icon_path: file("src-tauri/icons/icon.ico"), // the .msi reads only this one
            ..Default::default()
        },
        ..Default::default()
    };
    SettingsBuilder::new()
        .project_out_directory(out)
        .package_types(types)
        .package_settings(PackageSettings { product_name: PRODUCT.into(), version: version.into(), description: String::new(), homepage: None, authors: None, default_run: None })
        .bundle_settings(bundle)
        .binaries(vec![BundleBinary::new(PROGRAM.into(), true)])
        .binary_patching(false)
        .target(target.into())
        .build()
        .map_err(|e| e.to_string())
}

pub fn package(target: &str, exe: &Path, version: &str) -> Result<()> {
    let out = build::target_dir().join(target).join("package");
    // nothing of an earlier version may stay
    if out.exists() {
        std::fs::remove_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    }
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let windows = target.contains("windows");
    let program = out.join(if windows { "textmason.exe" } else { PROGRAM });
    std::fs::copy(exe, &program).map_err(|e| format!("{}: {e}", exe.display()))?;
    let glibc = if target.contains("linux") { build::glibc(exe)? } else { String::new() };
    bundle_project(&settings(target, &out, version, &glibc)?).map_err(|e| format!("packaging failed: {e}"))?;
    let bundle = out.join("bundle");
    if windows {
        portable::write(&program, version, &bundle.join("portable").join(format!("{PRODUCT}_{version}_x64-portable.zip")))?;
    }
    check::sizes(&bundle)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rule Tauri used for 0.3.0; the .msi of that version has this code.
    #[test]
    fn upgrade_code_is_the_one_of_0_3_0() {
        assert_eq!(UPGRADE_CODE, Uuid::new_v5(&Uuid::NAMESPACE_DNS, format!("{PRODUCT}.exe.app.x64").as_bytes()));
    }

    #[test]
    fn settings_match_the_tauri_configuration() {
        let conf = std::fs::read_to_string(root().join("src-tauri/tauri.conf.json")).unwrap();
        for part in [format!("\"productName\": \"{PRODUCT}\""), format!("\"identifier\": \"{IDENTIFIER}\""), format!("\"minimumSystemVersion\": \"{}\"", build::MIN_MACOS), "\"installMode\": \"currentUser\"".into()] {
            assert!(conf.contains(&part), "{part}");
        }
        let dir = std::env::temp_dir();
        for t in ["x86_64-pc-windows-msvc", "aarch64-apple-darwin", "x86_64-unknown-linux-gnu"] {
            let s = settings(t, &dir, "0.4.0", "2.35").unwrap();
            assert_eq!((s.product_name(), s.bundle_identifier(), s.publisher(), s.version_string()), (PRODUCT, IDENTIFIER, Some(PRODUCT), "0.4.0"));
            assert_eq!(s.main_binary_name().unwrap(), PROGRAM);
            assert!(s.license_file().unwrap().is_file());
            assert!(s.windows().icon_path.is_file());
        }
    }
}
