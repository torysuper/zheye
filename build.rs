fn main() {
    let sources = [
        "src/macos.m",
        "src/pin.m",
        "src/canvas.m",
        "src/scroll.m",
        "src/assistant.m",
        "src/models.m",
        "src/translation.m",
    ];
    for file in sources
        .iter()
        .chain(["src/ui.h", "src/win/ocr.cpp", "packaging/AppIcon.icns"].iter())
    {
        println!("cargo:rerun-if-changed={file}");
    }
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "macos" {
        cc::Build::new()
            .files(sources)
            .flag("-fobjc-arc")
            .flag("-mmacosx-version-min=14.0")
            .compile("zheye_macos");
        for framework in [
            "AppKit",
            "Carbon",
            "CoreGraphics",
            "CoreText",
            "CoreMedia",
            "CoreVideo",
            "ImageIO",
            "QuartzCore",
            "ScreenCaptureKit",
            "UniformTypeIdentifiers",
            "Security",
            "ServiceManagement",
            "Vision",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    } else if target_os == "windows" {
        let crt_static = std::env::var("CARGO_CFG_TARGET_FEATURE")
            .unwrap_or_default()
            .split(',')
            .any(|f| f == "crt-static");
        cc::Build::new()
            .cpp(true)
            .static_crt(crt_static)
            .file("src/win/ocr.cpp")
            .flag_if_supported("/std:c++20")
            .flag_if_supported("/EHsc")
            .flag_if_supported("/permissive-")
            .flag_if_supported("/utf-8")
            .compile("zheye_win_ocr");
        println!("cargo:rustc-link-lib=windowsapp");
        embed_windows_resources();
    }
}

fn embed_windows_resources() {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    let Ok(out_dir) = std::env::var("OUT_DIR").map(PathBuf::from) else {
        return;
    };
    let ico_path = out_dir.join("AppIcon.ico");
    let has_ico = build_ico_from_icns(Path::new("packaging/AppIcon.icns"), &ico_path);

    let pkg_ver = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.1.0".into());
    let mut nums = [0u16; 4];
    for (i, part) in pkg_ver
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .take(4)
        .enumerate()
    {
        nums[i] = part.parse().unwrap_or(0);
    }
    let ver_comma = format!("{},{},{},{}", nums[0], nums[1], nums[2], nums[3]);
    let ico_escaped = ico_path.to_string_lossy().replace('\\', "\\\\");
    let icon_line = if has_ico {
        format!("1 ICON \"{ico_escaped}\"\n")
    } else {
        String::new()
    };

    let rc_content = format!(
        "#pragma code_page(65001)\n\
         {icon_line}\
         1 VERSIONINFO\n\
         FILEVERSION {ver_comma}\n\
         PRODUCTVERSION {ver_comma}\n\
         FILEFLAGSMASK 0x3fL\n\
         FILEFLAGS 0x0L\n\
         FILEOS 0x40004L\n\
         FILETYPE 0x1L\n\
         FILESUBTYPE 0x0L\n\
         BEGIN\n\
             BLOCK \"StringFileInfo\"\n\
             BEGIN\n\
                 BLOCK \"080404b0\"\n\
                 BEGIN\n\
                     VALUE \"CompanyName\", \"Zheye\\0\"\n\
                     VALUE \"FileDescription\", \"折页桌面工具集\\0\"\n\
                     VALUE \"FileVersion\", \"{pkg_ver}\\0\"\n\
                     VALUE \"InternalName\", \"zheye\\0\"\n\
                     VALUE \"OriginalFilename\", \"zheye.exe\\0\"\n\
                     VALUE \"ProductName\", \"折页\\0\"\n\
                     VALUE \"ProductVersion\", \"{pkg_ver}\\0\"\n\
                 END\n\
             END\n\
             BLOCK \"VarFileInfo\"\n\
             BEGIN\n\
                 VALUE \"Translation\", 0x0804, 1200\n\
             END\n\
         END\n"
    );

    let rc_path = out_dir.join("zheye.rc");
    let res_path = out_dir.join("zheye.res");
    if std::fs::write(&rc_path, rc_content).is_err() {
        println!("cargo:warning=无法写入 zheye.rc，跳过图标与版本资源");
        return;
    }

    let Some(rc_bin) = find_rc_exe() else {
        println!(
            "cargo:warning=找不到 rc.exe，本次构建不含应用图标与版本信息（安装 Visual Studio 生成工具的 Windows SDK 后重试）"
        );
        return;
    };
    let ok = Command::new(rc_bin)
        .args(["/nologo", "/fo"])
        .arg(&res_path)
        .arg(&rc_path)
        .status()
        .is_ok_and(|s| s.success());
    if ok && res_path.is_file() {
        println!("cargo:rustc-link-arg-bins={}", res_path.display());
    } else {
        println!("cargo:warning=rc.exe 未能生成资源文件，图标与版本信息缺失");
    }
}

fn find_rc_exe() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    // 允许显式指定，CI 或自定义工具链可用 RC_EXE 覆盖。
    if let Some(explicit) = std::env::var_os("RC_EXE") {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return Some(path);
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let cand = dir.join("rc.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    if let Ok(sdk_dir) = std::env::var("WindowsSdkDir") {
        let base = PathBuf::from(&sdk_dir).join("bin");
        if let Ok(ver) = std::env::var("WindowsSDKVersion") {
            let clean = ver.trim_matches('\\');
            let cand = base.join(clean).join("x64").join("rc.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
        let cand = base.join("x64").join("rc.exe");
        if cand.is_file() {
            return Some(cand);
        }
    }
    // Windows SDK 的 rc.exe 按版本分层存放，这里挑选版本号最高的可用副本。
    latest_windows_kit_rc().or_else(visual_studio_rc)
}

/// 在 `%ProgramFiles(x86)%\Windows Kits\10\bin\<version>\x64\` 下寻找版本号最高的 rc.exe。
fn latest_windows_kit_rc() -> Option<std::path::PathBuf> {
    use std::path::{Path, PathBuf};
    let mut best: Option<(Vec<u64>, PathBuf)> = None;
    for key in ["ProgramFiles(x86)", "ProgramFiles"] {
        let Ok(base) = std::env::var(key) else {
            continue;
        };
        let root = Path::new(&base).join("Windows Kits").join("10").join("bin");
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let cand = dir.join("x64").join("rc.exe");
            if !cand.is_file() {
                continue;
            }
            let name = dir.file_name().unwrap_or_default().to_string_lossy().to_string();
            let version: Vec<u64> = name
                .split('.')
                .map(|part| part.parse::<u64>().unwrap_or(0))
                .collect();
            if best.as_ref().is_none_or(|(current, _)| version > *current) {
                best = Some((version, cand));
            }
        }
    }
    best.map(|(_, path)| path)
}

/// 通过 vswhere 或目录枚举寻找 Visual Studio 的 MSVC 工具链中的 rc.exe。
fn visual_studio_rc() -> Option<std::path::PathBuf> {
    use std::path::{Path, PathBuf};
    use std::process::Command;
    for key in ["ProgramFiles(x86)", "ProgramFiles"] {
        let Ok(base) = std::env::var(key) else {
            continue;
        };
        let installer = Path::new(&base)
            .join("Microsoft Visual Studio")
            .join("Installer")
            .join("vswhere.exe");
        if installer.is_file()
            && let Ok(output) = Command::new(&installer)
                .args([
                    "-latest",
                    "-products",
                    "*",
                    "-requires",
                    "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
                    "-find",
                    "VC\\Tools\\MSVC\\**\\bin\\Hostx64\\x64\\rc.exe",
                ])
                .output()
        {
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                let cand = PathBuf::from(line.trim());
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
        let root = Path::new(&base).join("Microsoft Visual Studio").join("2022");
        let Ok(editions) = std::fs::read_dir(&root) else {
            continue;
        };
        for edition in editions.flatten() {
            let msvc = edition.path().join("VC").join("Tools").join("MSVC");
            let Ok(versions) = std::fs::read_dir(&msvc) else {
                continue;
            };
            for version in versions.flatten() {
                let cand = version
                    .path()
                    .join("bin")
                    .join("Hostx64")
                    .join("x64")
                    .join("rc.exe");
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }
    None
}

/// Extracts PNG frames (<= 256x256) from Apple `.icns` and packs them into a Windows `.ico`.
fn build_ico_from_icns(icns_path: &std::path::Path, ico_path: &std::path::Path) -> bool {
    const PNG_SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    let Ok(bytes) = std::fs::read(icns_path) else {
        return false;
    };
    if bytes.len() < 16 || &bytes[0..4] != b"icns" {
        return false;
    }
    let mut frames: Vec<(u32, &[u8])> = Vec::new();
    let mut pos = 8usize;
    while pos + 8 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]])
            as usize;
        if len < 16 || pos + len > bytes.len() {
            break;
        }
        let payload = &bytes[pos + 8..pos + len];
        pos += len;
        // PNG header + IHDR width/height at offsets 16..24
        if payload.len() >= 24 && &payload[0..8] == PNG_SIG && &payload[12..16] == b"IHDR" {
            let w = u32::from_be_bytes([payload[16], payload[17], payload[18], payload[19]]);
            let h = u32::from_be_bytes([payload[20], payload[21], payload[22], payload[23]]);
            if w == h && (16..=256).contains(&w) && !frames.iter().any(|(ew, _)| *ew == w) {
                frames.push((w, payload));
            }
        }
    }
    if frames.is_empty() {
        return false;
    }
    frames.sort_by_key(|(w, _)| *w);

    let count = frames.len() as u16;
    let mut ico = Vec::with_capacity(6 + frames.len() * 16 + 65536);
    ico.extend_from_slice(&0u16.to_le_bytes()); // reserved
    ico.extend_from_slice(&1u16.to_le_bytes()); // type = 1 (ICON)
    ico.extend_from_slice(&count.to_le_bytes());

    let mut data_offset = (6 + frames.len() * 16) as u32;
    for &(dim, png) in &frames {
        let dim_byte = if dim >= 256 { 0u8 } else { dim as u8 };
        let size = png.len() as u32;
        ico.push(dim_byte); // width
        ico.push(dim_byte); // height
        ico.push(0); // palette colors
        ico.push(0); // reserved
        ico.extend_from_slice(&1u16.to_le_bytes()); // planes
        ico.extend_from_slice(&32u16.to_le_bytes()); // bpp
        ico.extend_from_slice(&size.to_le_bytes());
        ico.extend_from_slice(&data_offset.to_le_bytes());
        data_offset += size;
    }
    for &(_, png) in &frames {
        ico.extend_from_slice(png);
    }
    std::fs::write(ico_path, ico).is_ok()
}
