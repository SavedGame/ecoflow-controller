use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=build.rs");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let ico_path = out_dir.join("app.ico");
    let rc_path = out_dir.join("app.rc");
    let res_path = out_dir.join("app.res");

    // Строгий плоский чёрный квадрат (#121212) с чёткой белой буквой «E»
    let ico_bytes = generate_flat_e_ico([0x12, 0x12, 0x12]);
    fs::write(&ico_path, ico_bytes).expect("write app.ico");

    let manifest_abs = fs::canonicalize("app.manifest")
        .unwrap_or_else(|_| PathBuf::from("app.manifest"));
    let manifest_rc = escape_rc_path(&manifest_abs);
    let ico_rc = escape_rc_path(&ico_path);

    let rc_content = format!(
        r#"1 24 "{manifest_rc}"
1 ICON "{ico_rc}"

1 VERSIONINFO
FILEVERSION 1,0,0,0
PRODUCTVERSION 1,0,0,0
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "CompanyName", "SavedGame\0"
            VALUE "FileDescription", "Lightweight EcoFlow Passive BLE Monitor\0"
            VALUE "FileVersion", "1.0.0.0\0"
            VALUE "InternalName", "ecoflow_controller\0"
            VALUE "LegalCopyright", "Copyright (C) 2026 SavedGame\0"
            VALUE "OriginalFilename", "ecoflow_controller_v1.exe\0"
            VALUE "ProductName", "EcoFlow Controller\0"
            VALUE "ProductVersion", "1.0.0.0\0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#
    );
    fs::write(&rc_path, rc_content).expect("write app.rc");

    if let Some(rc_exe) = find_rc_exe() {
        let status = Command::new(rc_exe)
            .arg("/nologo")
            .arg("/fo")
            .arg(&res_path)
            .arg(&rc_path)
            .status();
        if matches!(status, Ok(s) if s.success()) {
            println!("cargo:rustc-link-arg={}", res_path.display());
            return;
        }
    }
    println!("cargo:warning=rc.exe not found; resources not embedded");
}

fn escape_rc_path(p: &Path) -> String {
    let s = p.to_string_lossy().replace("\\\\?\\", "");
    s.replace('\\', "\\\\")
}

fn find_rc_exe() -> Option<PathBuf> {
    if let Ok(path) = Command::new("where").arg("rc.exe").output() {
        if path.status.success() {
            if let Some(line) = String::from_utf8_lossy(&path.stdout).lines().next() {
                let p = PathBuf::from(line.trim());
                if p.exists() {
                    return Some(p);
                }
            }
        }
    }
    let kits = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(entries) = fs::read_dir(kits) {
        let mut candidates: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path().join("x64").join("rc.exe"))
            .filter(|p| p.exists())
            .collect();
        candidates.sort();
        return candidates.pop();
    }
    None
}

fn generate_flat_e_ico(bg_rgb: [u8; 3]) -> Vec<u8> {
    const W: usize = 32;
    const H: usize = 32;
    let mut pixels = vec![[bg_rgb[2], bg_rgb[1], bg_rgb[0], 255u8]; W * H];
    let white = [255u8, 255, 255, 255];
    let mut fill = |x0: usize, y0: usize, x1: usize, y1: usize| {
        for y in y0..y1 {
            for x in x0..x1 {
                pixels[y * W + x] = white;
            }
        }
    };
    fill(8, 5, 13, 27);
    fill(8, 5, 24, 10);
    fill(8, 14, 21, 18);
    fill(8, 22, 24, 27);

    let dib_size = 40 + W * H * 4 + H * 4;
    let mut out = Vec::with_capacity(22 + dib_size);
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.push(W as u8);
    out.push(H as u8);
    out.push(0);
    out.push(0);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&(dib_size as u32).to_le_bytes());
    out.extend_from_slice(&22u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(W as i32).to_le_bytes());
    out.extend_from_slice(&((H * 2) as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&((W * H * 4) as u32).to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    for y in (0..H).rev() {
        for x in 0..W {
            out.extend_from_slice(&pixels[y * W + x]);
        }
    }
    out.resize(out.len() + H * 4, 0u8);
    out
}
