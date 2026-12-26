//! Process-wide CEF (Chromium 158) runtime lifecycle and macOS `CrAppProtocol` bridge.
//!
//! Ensures `GPUIApplication` conforms to `CrAppProtocol`, `CrAppControlProtocol`, and
//! `CefAppProtocol` before `cef::initialize` runs, instantiates `[GPUIApplication sharedApplication]`
//! so GPUI's `platform` ivar is preserved, and drives CEF's external message pump on AppKit's
//! main dispatch queue.

use std::cell::RefCell;
use std::ffi::{CStr, CString, c_void};
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use cef::{
    App, Browser, BrowserProcessHandler, CefString, CommandLine, ImplApp, ImplBrowser,
    ImplBrowserHost, ImplBrowserProcessHandler, ImplCommandLine, LogSeverity, Settings, WrapApp,
    WrapBrowserProcessHandler, args::Args, rc::Rc as _, wrap_app, wrap_browser_process_handler,
};
use dispatch2::{DispatchQueue, DispatchTime};
use objc2::ffi::{
    class_addMethod, class_addProtocol, class_getInstanceMethod, method_getImplementation,
    method_getTypeEncoding, method_setImplementation, objc_allocateProtocol, objc_getProtocol,
    objc_registerProtocol, protocol_addProtocol,
};
use objc2::runtime::{AnyClass, AnyObject, AnyProtocol, Bool, Imp, Sel};
use objc2::{msg_send, sel};

const FRAMEWORK_NAME: &str = "Chromium Embedded Framework.framework";
const FRAMEWORK_BIN: &str = "Chromium Embedded Framework";
const HELPER_BIN: &str = "rushdino-cef-helper";
const PUMP_TICK_MS: u64 = 16;

static INIT_RESULT: OnceLock<Result<(), String>> = OnceLock::new();
static HANDLING_SEND_EVENT: AtomicBool = AtomicBool::new(false);
static ORIG_SEND_EVENT: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static APP_PATCHED: AtomicBool = AtomicBool::new(false);
static PUMP_SCHEDULED: AtomicBool = AtomicBool::new(false);
static TICK_RUNNING: AtomicBool = AtomicBool::new(false);
static IN_PUMP: AtomicBool = AtomicBool::new(false);
static SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);
static SHUTDOWN_DONE: AtomicBool = AtomicBool::new(false);
static ACTIVE_BROWSERS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static BROWSER_REGISTRY: RefCell<Vec<Browser>> = const { RefCell::new(Vec::new()) };
}

struct SendEventGuard(bool);

impl Drop for SendEventGuard {
    fn drop(&mut self) {
        HANDLING_SEND_EVENT.store(self.0, Ordering::SeqCst);
    }
}

extern "C" fn is_handling_send_event(_this: &AnyObject, _cmd: Sel) -> Bool {
    Bool::new(HANDLING_SEND_EVENT.load(Ordering::SeqCst))
}

extern "C" fn set_handling_send_event(_this: &AnyObject, _cmd: Sel, flag: Bool) {
    HANDLING_SEND_EVENT.store(flag.as_bool(), Ordering::SeqCst);
}

extern "C-unwind" fn swizzled_send_event(this: &AnyObject, cmd: Sel, event: *mut AnyObject) {
    let orig_ptr = ORIG_SEND_EVENT.load(Ordering::SeqCst);
    if orig_ptr.is_null() {
        return;
    }
    let prev = HANDLING_SEND_EVENT.swap(true, Ordering::SeqCst);
    let _guard = SendEventGuard(prev);
    let orig: extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) =
        unsafe { std::mem::transmute(orig_ptr) };
    orig(this, cmd, event);
}

fn ensure_protocol(name: &CStr, parent: Option<&CStr>) -> *const AnyProtocol {
    unsafe {
        let existing = objc_getProtocol(name.as_ptr());
        if !existing.is_null() {
            return existing;
        }
        let proto = objc_allocateProtocol(name.as_ptr());
        if proto.is_null() {
            return std::ptr::null();
        }
        if let Some(parent_name) = parent {
            let parent_proto = objc_getProtocol(parent_name.as_ptr());
            if !parent_proto.is_null() {
                protocol_addProtocol(proto, parent_proto);
            }
        }
        objc_registerProtocol(proto);
        proto
    }
}

/// Patches `GPUIApplication` (or `NSApplication` if GPUI's subclass is absent) to conform to
/// `CrAppProtocol`, `CrAppControlProtocol`, and `CefAppProtocol`, and ensures the global `NSApp`
/// singleton is created with that class before `cef::initialize` executes.
fn patch_gpui_application() {
    if APP_PATCHED.swap(true, Ordering::SeqCst) {
        return;
    }
    #[cfg(target_arch = "aarch64")]
    const GET_ENC: &CStr = c"B@:";
    #[cfg(not(target_arch = "aarch64"))]
    const GET_ENC: &CStr = c"c@:";
    #[cfg(target_arch = "aarch64")]
    const SET_ENC: &CStr = c"v@:B";
    #[cfg(not(target_arch = "aarch64"))]
    const SET_ENC: &CStr = c"v@:c";

    let target_cls = AnyClass::get(c"GPUIApplication")
        .or_else(|| AnyClass::get(c"NSApplication"))
        .expect("NSApplication class missing");
    let cls_ptr = target_cls as *const AnyClass as *mut AnyClass;

    unsafe {
        let cr_app = ensure_protocol(c"CrAppProtocol", None);
        let cr_control = ensure_protocol(c"CrAppControlProtocol", Some(c"CrAppProtocol"));
        let cef_app = ensure_protocol(c"CefAppProtocol", Some(c"CrAppControlProtocol"));

        let get_imp: Imp = std::mem::transmute::<extern "C" fn(&AnyObject, Sel) -> Bool, Imp>(
            is_handling_send_event,
        );
        let set_imp: Imp = std::mem::transmute::<extern "C" fn(&AnyObject, Sel, Bool), Imp>(
            set_handling_send_event,
        );

        let _ = class_addMethod(
            cls_ptr,
            sel!(isHandlingSendEvent),
            get_imp,
            GET_ENC.as_ptr(),
        );
        let _ = class_addMethod(
            cls_ptr,
            sel!(setHandlingSendEvent:),
            set_imp,
            SET_ENC.as_ptr(),
        );

        for proto in [cr_app, cr_control, cef_app] {
            if !proto.is_null() {
                let _ = class_addProtocol(cls_ptr, proto);
            }
        }

        let send_sel = sel!(sendEvent:);
        let method = class_getInstanceMethod(cls_ptr, send_sel);
        if !method.is_null()
            && let Some(orig_imp) = method_getImplementation(method)
        {
            let types = method_getTypeEncoding(method);
            ORIG_SEND_EVENT.store(orig_imp as *mut c_void, Ordering::SeqCst);
            let new_imp: Imp = std::mem::transmute::<
                extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject),
                Imp,
            >(swizzled_send_event);
            // Add an override on `GPUIApplication` itself first so `NSApplication` isn't mutated.
            let added = class_addMethod(cls_ptr, send_sel, new_imp, types);
            if !added.as_bool() {
                let _ = method_setImplementation(method, new_imp);
            }
        }

        // CRITICAL: materialize `[GPUIApplication sharedApplication]` before CEF calls
        // `[NSApplication sharedApplication]`, preserving GPUI's `platform` ivar.
        let _: *mut AnyObject = msg_send![target_cls, sharedApplication];
    }
}

struct CefPaths {
    framework_dir: PathBuf,
    framework_lib: PathBuf,
    subprocess_path: Option<PathBuf>,
}

fn resolve_cef_paths() -> Result<CefPaths, String> {
    let exe = std::env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?;
    let exe_dir = exe
        .parent()
        .ok_or_else(|| "current_exe has no parent directory".to_owned())?;

    // 1. Packaged `.app` bundle layout:
    //    RushDino.app/Contents/MacOS/RushDino
    //    RushDino.app/Contents/Frameworks/Chromium Embedded Framework.framework
    let bundled_fw = exe_dir.join("../Frameworks").join(FRAMEWORK_NAME);
    if bundled_fw.is_dir() {
        let framework_dir = bundled_fw
            .canonicalize()
            .map_err(|e| format!("failed to canonicalize bundled CEF framework: {e}"))?;
        let framework_lib = framework_dir.join(FRAMEWORK_BIN);
        if !framework_lib.is_file() {
            return Err(format!("CEF binary missing at {}", framework_lib.display()));
        }
        return Ok(CefPaths {
            framework_dir,
            framework_lib,
            subprocess_path: None,
        });
    }

    // 2. Unbundled dev/test layout (`cargo run`, `cargo test --test browser_ui`).
    let cef_dir = cef::sys::get_cef_dir().ok_or_else(|| {
        "CEF directory not found; rebuild desktop crate or set CEF_PATH".to_owned()
    })?;
    let framework_dir = cef_dir
        .join(FRAMEWORK_NAME)
        .canonicalize()
        .map_err(|e| format!("CEF framework missing in {}: {e}", cef_dir.display()))?;
    let framework_lib = framework_dir.join(FRAMEWORK_BIN);
    if !framework_lib.is_file() {
        return Err(format!("CEF binary missing at {}", framework_lib.display()));
    }

    // Search upward to handle `target/<profile>/`, `target/<profile>/deps/`, and
    // Cargo 1.100's `target/<profile>/build/<pkg>/<hash>/out/` test binary layouts.
    let subprocess_path = Some(
        exe_dir
            .ancestors()
            .take(6)
            .map(|dir| dir.join(HELPER_BIN))
            .find(|candidate| candidate.is_file())
            .ok_or_else(|| {
                format!(
                    "{HELPER_BIN} not found near {} (build it with `cargo build --bin {HELPER_BIN}`)",
                    exe.display()
                )
            })?,
    );

    Ok(CefPaths {
        framework_dir,
        framework_lib,
        subprocess_path,
    })
}

fn cache_dir_path() -> Result<PathBuf, String> {
    let dir = if std::env::var_os("RUSHDINO_CEF_TEMP_PROFILE").is_some()
        || cfg!(feature = "visual-snapshot")
    {
        std::env::temp_dir().join(format!("rushdino-cef-profile-{}", std::process::id()))
    } else {
        dirs::data_local_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("rushdino")
            .join("cef-profile")
    };
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("could not create CEF profile dir {}: {e}", dir.display()))?;
    Ok(dir)
}

fn schedule_pump_work(delay_ms: i64) {
    if SHUTTING_DOWN.load(Ordering::SeqCst) {
        return;
    }
    if PUMP_SCHEDULED.swap(true, Ordering::SeqCst) {
        return;
    }
    let work = || {
        PUMP_SCHEDULED.store(false, Ordering::SeqCst);
        pump_events();
    };
    if delay_ms <= 0 {
        DispatchQueue::main().exec_async(work);
    } else {
        let clamped = Duration::from_millis(delay_ms.clamp(1, 50) as u64);
        let when = DispatchTime::try_from(clamped).unwrap_or(DispatchTime::NOW);
        let _ = DispatchQueue::main().after(when, work);
    }
}

fn ensure_pump_tick_running() {
    if SHUTTING_DOWN.load(Ordering::SeqCst) {
        return;
    }
    if TICK_RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    schedule_next_tick();
}

fn schedule_next_tick() {
    let when =
        DispatchTime::try_from(Duration::from_millis(PUMP_TICK_MS)).unwrap_or(DispatchTime::NOW);
    let _ = DispatchQueue::main().after(when, || {
        if SHUTTING_DOWN.load(Ordering::SeqCst) || ACTIVE_BROWSERS.load(Ordering::SeqCst) == 0 {
            TICK_RUNNING.store(false, Ordering::SeqCst);
            return;
        }
        pump_events();
        schedule_next_tick();
    });
}

wrap_browser_process_handler! {
    struct RushBrowserProcessHandler;

    impl BrowserProcessHandler {
        fn on_schedule_message_pump_work(&self, delay_ms: i64) {
            schedule_pump_work(delay_ms);
        }
    }
}

wrap_app! {
    struct RushCefApp;

    impl App {
        fn on_before_command_line_processing(
            &self,
            _process_type: Option<&CefString>,
            command_line: Option<&mut CommandLine>,
        ) {
            if let Some(cmd) = command_line {
                // Avoid macOS Keychain prompts when running ad-hoc or dev builds.
                cmd.append_switch(Some(&CefString::from("use-mock-keychain")));
            }
        }

        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            Some(RushBrowserProcessHandler::new())
        }
    }
}

fn path_to_cef_string(path: &Path) -> CefString {
    CefString::from(path.to_string_lossy().as_ref())
}

/// Initializes the process-wide CEF (Chromium) runtime. Must be called on the main thread
/// before GPUI starts `[NSApp run]`.
pub fn init_runtime() -> Result<(), String> {
    INIT_RESULT
        .get_or_init(|| {
            patch_gpui_application();
            let paths = resolve_cef_paths()?;
            let lib_cstr = CString::new(paths.framework_lib.as_os_str().as_bytes())
                .map_err(|_| "CEF framework path contains NUL byte".to_owned())?;
            if unsafe { cef::load_library(Some(&*lib_cstr.as_ptr().cast())) } != 1 {
                return Err(format!(
                    "failed to load CEF framework from {}",
                    paths.framework_lib.display()
                ));
            }
            let _ = cef::api_hash(cef::sys::CEF_API_VERSION_LAST, 0);

            let profile_dir = cache_dir_path()?;
            let settings = Settings {
                no_sandbox: 1,
                external_message_pump: 1,
                multi_threaded_message_loop: 0,
                windowless_rendering_enabled: 0,
                framework_dir_path: path_to_cef_string(&paths.framework_dir),
                browser_subprocess_path: paths
                    .subprocess_path
                    .as_deref()
                    .map(path_to_cef_string)
                    .unwrap_or_default(),
                root_cache_path: path_to_cef_string(&profile_dir),
                persist_session_cookies: 1,
                log_severity: LogSeverity::WARNING,
                ..Settings::default()
            };

            let args = Args::new();
            let mut app: App = RushCefApp::new();
            let ok = cef::initialize(
                Some(args.as_main_args()),
                Some(&settings),
                Some(&mut app),
                std::ptr::null_mut(),
            );
            if ok != 1 {
                return Err("cef::initialize returned failure".to_owned());
            }
            Ok(())
        })
        .clone()
}

/// Returns `true` if `init_runtime()` succeeded.
pub fn is_initialized() -> bool {
    matches!(INIT_RESULT.get(), Some(Ok(())))
}

/// Drives one iteration of CEF's external message pump on the main thread.
pub fn pump_events() {
    if !is_initialized() || SHUTDOWN_DONE.load(Ordering::SeqCst) {
        return;
    }
    if IN_PUMP.swap(true, Ordering::SeqCst) {
        return;
    }
    cef::do_message_loop_work();
    IN_PUMP.store(false, Ordering::SeqCst);
}

/// Registers a live browser so `shutdown()` can force-close it before `cef::shutdown()`.
pub fn register_browser(browser: &Browser) {
    let id = browser.identifier();
    ACTIVE_BROWSERS.fetch_add(1, Ordering::SeqCst);
    BROWSER_REGISTRY.with(|list| {
        let mut list = list.borrow_mut();
        if !list.iter().any(|b| b.identifier() == id) {
            list.push(browser.clone());
        }
    });
    ensure_pump_tick_running();
}

/// Removes a closed browser from the active registry.
pub fn unregister_browser(identifier: i32) {
    let removed = BROWSER_REGISTRY.with(|list| {
        let mut list = list.borrow_mut();
        let before = list.len();
        list.retain(|b| b.identifier() != identifier);
        before - list.len()
    });
    if removed > 0 {
        let _ = ACTIVE_BROWSERS.try_update(Ordering::SeqCst, Ordering::SeqCst, |cur| {
            Some(cur.saturating_sub(removed))
        });
    }
}

/// Closes all remaining CEF browsers and shuts down the CEF runtime. Safe to call repeatedly.
pub fn shutdown() {
    if !is_initialized() || SHUTDOWN_DONE.swap(true, Ordering::SeqCst) {
        return;
    }
    SHUTTING_DOWN.store(true, Ordering::SeqCst);

    let remaining: Vec<Browser> = BROWSER_REGISTRY.with(|list| list.borrow().clone());
    for browser in remaining {
        if let Some(host) = browser.host() {
            host.close_browser(1);
        }
    }

    let deadline = Instant::now() + Duration::from_millis(300);
    while ACTIVE_BROWSERS.load(Ordering::SeqCst) > 0 && Instant::now() < deadline {
        cef::do_message_loop_work();
        std::thread::sleep(Duration::from_millis(10));
    }
    cef::do_message_loop_work();
    BROWSER_REGISTRY.with(|list| list.borrow_mut().clear());
    cef::shutdown();
}
