//! CEF subprocess helper executable for macOS.
//!
//! Also exposes `--print-cef-dir` so build and packaging scripts can locate
//! `Chromium Embedded Framework.framework` without probing Cargo's `OUT_DIR`.

#[cfg(target_os = "macos")]
fn main() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt as _;
    use std::path::{Path, PathBuf};

    if std::env::args().nth(1).as_deref() == Some("--print-cef-dir") {
        let dir = cef::sys::get_cef_dir().expect("CEF directory not found");
        println!("{}", dir.display());
        return;
    }

    fn resolve_framework_lib() -> PathBuf {
        // 1. Standard macOS .app helper layout:
        //    RushDino.app/Contents/Frameworks/RushDino Helper*.app/Contents/MacOS/<exe>
        if let Ok(exe) = std::env::current_exe()
            && let Some(parent) = exe.parent()
        {
            let bundled = parent
                .join("../../../Chromium Embedded Framework.framework/Chromium Embedded Framework");
            if let Ok(canonical) = bundled.canonicalize() {
                return canonical;
            }
        }
        // 2. Explicit `--framework-dir-path=<dir>` passed by CEF/Chromium.
        for arg in std::env::args().skip(1) {
            if let Some(dir) = arg.strip_prefix("--framework-dir-path=") {
                let candidate = Path::new(dir).join("Chromium Embedded Framework");
                if let Ok(canonical) = candidate.canonicalize() {
                    return canonical;
                }
            }
        }
        // 3. Fallback to compile-time/env CEF_DIR (unbundled dev/test runs).
        cef::sys::get_cef_dir()
            .expect("CEF directory not found")
            .join(cef::sys::FRAMEWORK_PATH)
            .canonicalize()
            .expect("Chromium Embedded Framework binary not found")
    }

    let framework_lib = resolve_framework_lib();
    let framework_cstr =
        CString::new(framework_lib.as_os_str().as_bytes()).expect("invalid framework path");
    // SAFETY: The helper loads CEF once before executing the subprocess. The CString
    // keeps the entire NUL-terminated path readable throughout the synchronous load.
    let loaded = unsafe { cef::sys::cef_load_library(framework_cstr.as_ptr()) };
    assert_eq!(
        loaded,
        1,
        "failed to load CEF framework from {}",
        framework_lib.display()
    );

    let _ = cef::api_hash(cef::sys::CEF_API_VERSION_LAST, 0);
    let args = cef::args::Args::new();
    let code = cef::execute_process(Some(args.as_main_args()), None, std::ptr::null_mut());
    cef::unload_library();
    std::process::exit(code.max(0));
}

#[cfg(not(target_os = "macos"))]
fn main() {}
