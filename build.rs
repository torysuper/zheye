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
    for file in sources.iter().chain(["src/ui.h", "src/win/ocr.cpp"].iter()) {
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
        cc::Build::new()
            .cpp(true)
            .file("src/win/ocr.cpp")
            .flag_if_supported("/std:c++20")
            .flag_if_supported("/EHsc")
            .flag_if_supported("/permissive-")
            .flag_if_supported("/utf-8")
            .compile("zheye_win_ocr");
        println!("cargo:rustc-link-lib=windowsapp");
    }
}
