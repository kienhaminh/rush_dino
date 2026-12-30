fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=../native/computer/Realtime.m");
        cc::Build::new()
            .file("../native/computer/Realtime.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("rushdino_live");
        for framework in [
            "AppKit",
            "Foundation",
            "ScreenCaptureKit",
            "CoreGraphics",
            "CoreMedia",
            "CoreVideo",
            "VideoToolbox",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
}
