use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=native/video");
        println!("cargo:rerun-if-changed=native/computer");
        cc::Build::new()
            .files([
                "native/computer/Control.m",
                "native/computer/Actions.m",
                "native/computer/Batch.m",
                "native/computer/Stream.m",
                "native/computer/Elements.m",
                "native/computer/Background.m",
                "native/computer/Cursor.m",
            ])
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("rushdino_computer");
        cc::Build::new()
            .files([
                "native/video/Bridge.m",
                "native/video/RDVideoView.m",
                "native/video/RDPlayhead.m",
                "native/video/RDReader.m",
                "native/video/RDSource.m",
                "native/video/RDSourceAudio.m",
            ])
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("rushdino_video_player");
        for framework in [
            "AppKit",
            "ScreenCaptureKit",
            "ApplicationServices",
            "Carbon",
            "Foundation",
            "AVFoundation",
            "VideoToolbox",
            "CoreMedia",
            "CoreVideo",
            "QuartzCore",
            "CoreImage",
            "CoreGraphics",
            "ImageIO",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
        return;
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir =
        PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let rc_file = manifest_dir.join("assets/windows/RushDino.rc");
    let ico_file = manifest_dir.join("assets/windows/AppIcon.ico");

    println!("cargo:rerun-if-changed={}", rc_file.display());
    println!("cargo:rerun-if-changed={}", ico_file.display());

    let rc_exe = find_rc_exe().expect("failed to locate Windows SDK rc.exe");
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let out_res = out_dir.join("RushDino.res");

    let status = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/fo")
        .arg(&out_res)
        .arg(&rc_file)
        .status()
        .expect("failed to run rc.exe");
    assert!(status.success(), "rc.exe failed with status {status}");

    println!("cargo:rustc-link-arg-bin=RushDino={}", out_res.display());
}

fn find_rc_exe() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let candidate = dir.join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") => "x64",
        Ok("aarch64") => "arm64",
        Ok("x86") => "x86",
        _ => "x64",
    };

    if let Some(sdk_dir) = std::env::var_os("WindowsSdkDir") {
        let bin = Path::new(&sdk_dir).join("bin");
        if let Some(found) = newest_sdk_rc(&bin, arch) {
            return Some(found);
        }
    }

    for env_key in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(pf) = std::env::var_os(env_key) {
            let bin = Path::new(&pf).join("Windows Kits/10/bin");
            if let Some(found) = newest_sdk_rc(&bin, arch) {
                return Some(found);
            }
        }
    }

    None
}

fn newest_sdk_rc(bin_dir: &Path, arch: &str) -> Option<PathBuf> {
    let mut versions: Vec<PathBuf> = std::fs::read_dir(bin_dir)
        .ok()?
        .filter_map(|e| e.ok().map(|entry| entry.path()))
        .filter(|p| p.is_dir())
        .collect();
    versions.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    for dir in versions {
        let candidate = dir.join(arch).join("rc.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let direct = bin_dir.join(arch).join("rc.exe");
    direct.is_file().then_some(direct)
}
