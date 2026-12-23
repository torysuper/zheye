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
    for file in sources.iter().chain(["src/ui.h"].iter()) {
        println!("cargo:rerun-if-changed={file}");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        cc::Build::new()
            .files(sources)
            .flag("-fobjc-arc")
            .flag("-mmacosx-version-min=14.0")
            .compile("zheye_macos");
        for framework in [
            "AppKit",
            "Carbon",
            "CoreGraphics",
            "CoreMedia",
            "CoreVideo",
            "ImageIO",
            "QuartzCore",
            "ScreenCaptureKit",
            "UniformTypeIdentifiers",
            "Security",
            "ServiceManagement",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
}
