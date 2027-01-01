//! The portable Windows version: a .zip with the program, the `portable` marker (settings stay in a `data` folder beside
//! the program) and a short README.
use crate::Result;
use std::io::{Cursor, Write};
use std::path::Path;
use zip::write::SimpleFileOptions;

const MARKER: &str = "This file makes TextMason portable: settings are kept in the \"data\" folder next to textmason.exe.\n";

fn readme(version: &str) -> String {
    format!(
        "TextMason {version} - portable version for Windows 10/11 (64-bit)

Start: double-click textmason.exe. Nothing is installed and no admin rights are needed.

Settings, recent files, extensions and unsaved work are kept in the \"data\" folder
next to textmason.exe (created on first start), so the whole folder can live on a
USB stick or in any folder you like. Keep the file named \"portable\" next to
textmason.exe: without it TextMason uses the normal per-user settings folder.

Update: close TextMason and copy the new files over the old ones; keep \"data\".

Windows may show \"Windows protected your PC\" because this build is not code-signed:
click More info, then Run anyway.

Remove: close TextMason and delete the folder.
"
    )
}

fn archive(exe: &[u8], version: &str) -> zip::result::ZipResult<Vec<u8>> {
    let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).compression_level(Some(9));
    let text = |s: &str| s.replace('\n', "\r\n").into_bytes();
    for (name, data) in [("textmason.exe", exe.to_vec()), ("portable", text(MARKER)), ("README.txt", text(&readme(version)))] {
        z.start_file(name, options)?;
        z.write_all(&data)?;
    }
    Ok(z.finish()?.into_inner())
}

pub fn write(exe: &Path, version: &str, out: &Path) -> Result<()> {
    let bytes = std::fs::read(exe).map_err(|e| format!("{}: {e}", exe.display()))?;
    let zipped = archive(&bytes, version).map_err(|e| format!("portable version: {e}"))?;
    let made = out.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(out, zipped));
    made.map_err(|e| format!("{}: {e}", out.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn has_the_program_the_marker_and_the_readme() {
        let mut z = zip::ZipArchive::new(Cursor::new(archive(b"MZ program", "0.4.0").unwrap())).unwrap();
        assert_eq!(z.file_names().map(|n| n.unwrap().into_owned()).collect::<Vec<_>>(), ["textmason.exe", "portable", "README.txt"]);
        let mut text = String::new();
        z.by_name("README.txt").unwrap().read_to_string(&mut text).unwrap();
        assert!(text.starts_with("TextMason 0.4.0 - portable") && text.contains("\r\n") && !text.contains("WebView2"));
        let mut exe = vec![];
        z.by_name("textmason.exe").unwrap().read_to_end(&mut exe).unwrap();
        assert_eq!(exe, b"MZ program");
    }
}
