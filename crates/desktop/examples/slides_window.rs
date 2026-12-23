//! Throwaway check of a deck in the app's own window, and of its show, on a real screen. Never merged.
#[cfg(target_os = "macos")]
#[path = "../tests/support/my_space.rs"]
mod my_space;

#[cfg(target_os = "macos")]
mod native {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use gpui::{
        App, AppContext as _, AsyncApp, Bounds, Entity, WindowBounds, WindowOptions, point, px,
        size,
    };
    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::{AnyClass, AnyObject, Bool, Sel};
    use objc2::sel;
    use objc2::{AllocAnyThread as _, Encoding, MainThreadMarker, RefEncode, msg_send};
    use objc2_app_kit::{
        NSApplication, NSBitmapImageFileType, NSBitmapImageRep, NSEvent, NSEventModifierFlags,
        NSEventType, NSView, NSWindow, NSWindowStyleMask,
    };
    use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};
    use objc2_web_kit::WKWebView;
    use rushdino_desktop::{
        app_menu,
        assets::RushAssets,
        fonts,
        models::spaces::FileKind,
        state::AppState,
        theme,
        views::file_page::{
            FilePage,
            snapshot::{self, Board},
        },
    };

    use crate::my_space::MySpace;

    const WIDE: f64 = 1280.;
    const HIGH: f64 = 800.;

    #[repr(C)]
    struct Image([u8; 0]);
    // SAFETY: how Objective-C names a CGImageRef.
    unsafe impl RefEncode for Image {
        const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGImage", &[]));
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGWindowListCreateImage(at: NSRect, list: u32, window: u32, how: u32) -> *mut Image;
    }

    /// The window as the screen shows it, web view included.
    fn shot(window: &NSWindow, file: &Path) {
        let nowhere = NSRect::new(
            NSPoint::new(f64::INFINITY, f64::INFINITY),
            NSSize::new(0., 0.),
        );
        // This window only (1 << 3), without its shadow (1 << 0).
        let image =
            unsafe { CGWindowListCreateImage(nowhere, 1 << 3, window.windowNumber() as u32, 1) };
        if image.is_null() {
            println!("FAIL  no picture of the window for {}", file.display());
            return;
        }
        let rep: Allocated<NSBitmapImageRep> = NSBitmapImageRep::alloc();
        let rep: Retained<NSBitmapImageRep> = unsafe { msg_send![rep, initWithCGImage: image] };
        let png = unsafe {
            rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
        };
        std::fs::write(file, png.expect("a PNG").to_vec()).unwrap();
        println!("SHOT  {}", file.display());
    }

    thread_local! { static HELD: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
    fn held() -> NSEventModifierFlags {
        NSEventModifierFlags(HELD.get())
    }

    extern "C-unwind" fn yes(_: *const AnyObject, _: Sel) -> Bool {
        Bool::YES
    }
    /// The window takes clicks and keys as the key window does, while the user works elsewhere.
    fn act_as_key(window: &NSWindow) {
        let object: &AnyObject = window.as_ref();
        let app = objc2::class!(NSApplication);
        let same: extern "C-unwind" fn(*const AnyObject, Sel) -> Bool = yes;
        for (class, name) in [
            (object.class(), sel!(isKeyWindow)),
            (object.class(), sel!(isMainWindow)),
            (app, sel!(isActive)),
        ] {
            unsafe {
                let class = std::ptr::from_ref::<AnyClass>(class).cast_mut();
                objc2::ffi::class_replaceMethod(
                    class,
                    name,
                    std::mem::transmute::<
                        extern "C-unwind" fn(*const AnyObject, Sel) -> Bool,
                        unsafe extern "C-unwind" fn(),
                    >(same),
                    c"B@:".as_ptr(),
                );
            }
        }
        let name = NSString::from_str("NSWindowDidBecomeKeyNotification");
        unsafe {
            let center: Retained<AnyObject> =
                msg_send![objc2::class!(NSNotificationCenter), defaultCenter];
            let _: () = msg_send![&*center, postNotificationName: &*name, object: object];
        }
    }
    fn web_view(view: &NSView) -> Option<Retained<NSView>> {
        view.subviews().iter().find_map(|sub| {
            if sub.downcast_ref::<WKWebView>().is_some() {
                Some(sub)
            } else {
                web_view(&sub)
            }
        })
    }

    fn mouse(window: &NSWindow, kind: NSEventType, x: f64, y: f64, clicks: isize) {
        let height = window.contentView().unwrap().frame().size.height;
        let pressure = f32::from(u8::from(kind == NSEventType::LeftMouseDown));
        let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind, NSPoint::new(x, height - y), held(), 0., window.windowNumber(), None, 0, clicks, pressure,
        );
        if let Some(event) = event {
            window.sendEvent(&event);
        }
    }

    fn key(window: &NSWindow, chars: &str, code: u16, command: bool) {
        let flags = if command {
            NSEventModifierFlags::Command
        } else {
            NSEventModifierFlags::empty()
        };
        let chars = NSString::from_str(chars);
        for kind in [NSEventType::KeyDown, NSEventType::KeyUp] {
            let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                kind, NSPoint::new(0., 0.), flags, 0., window.windowNumber(), None, &chars, &chars, false, code,
            );
            let Some(event) = event else { continue };
            // Command keys go to key equivalents first, as the app itself sends them.
            if command && kind == NSEventType::KeyDown && window.performKeyEquivalent(&event) {
                println!("INFO  ⌘{chars} was taken as a key equivalent");
                continue;
            }
            window.sendEvent(&event);
        }
    }

    /// Clicks the button of the last slide, whose script then never ends.
    fn hang(show: &NSWindow) {
        let area = show.frame().size;
        let z = (area.width / 1920.).min(area.height / 1080.);
        let x = (area.width - 1920. * z) / 2. + 290. * z;
        let y = (area.height - 1080. * z) / 2. + 940. * z;
        mouse(show, NSEventType::LeftMouseDown, x, y, 1);
        mouse(show, NSEventType::LeftMouseUp, x, y, 1);
    }

    /// What the board says in place of the slide. It says nothing while it hangs itself.
    fn note_of(show: &NSWindow) -> std::rc::Rc<std::cell::RefCell<Option<String>>> {
        let said = std::rc::Rc::new(std::cell::RefCell::new(None));
        let Some(web) = web_view(&show.contentView().unwrap()) else {
            return said;
        };
        let web = web.downcast_ref::<WKWebView>().unwrap();
        let tell = said.clone();
        let done = block2::RcBlock::new(
            move |value: *mut AnyObject, _: *mut objc2_foundation::NSError| {
                let text = unsafe { value.as_ref() }.and_then(|v| v.downcast_ref::<NSString>());
                *tell.borrow_mut() = text.map(ToString::to_string);
            },
        );
        let script = NSString::from_str(
            "[...document.querySelectorAll('.note')].map((note) => note.textContent).join() || 'no note'",
        );
        unsafe { web.evaluateJavaScript_completionHandler(&script, Some(&done)) };
        said
    }

    /// The process that runs what the show's web view shows.
    fn process_of(show: &NSWindow) -> i32 {
        let web = web_view(&show.contentView().unwrap()).expect("the web view");
        unsafe { msg_send![&*web, _webProcessIdentifier] }
    }

    /// Its processor share in percent, or nothing once it is gone.
    fn share(pid: i32) -> Option<f32> {
        let out = std::process::Command::new("/bin/ps")
            .args(["-o", "pcpu=", "-p", &pid.to_string()])
            .output()
            .unwrap();
        let share = String::from_utf8_lossy(&out.stdout)
            .trim()
            .replace(',', ".");
        share.parse().ok()
    }

    fn seen(window: &NSWindow) -> bool {
        window
            .occlusionState()
            .contains(objc2_app_kit::NSWindowOcclusionState::Visible)
    }

    struct Run {
        dim: f64,
        page: Entity<FilePage>,
        space: Arc<MySpace>,
        window: Retained<NSWindow>,
        out: PathBuf,
        failed: usize,
        shots: usize,
    }
    struct Held(Entity<AppState>);
    impl gpui::Global for Held {}
    struct Closed;
    impl gpui::Global for Closed {}

    async fn pause(cx: &mut AsyncApp, ms: u64) {
        cx.background_executor()
            .timer(Duration::from_millis(ms))
            .await;
    }

    impl Run {
        fn check(&mut self, what: &str, ok: bool) {
            println!("{}  {what}", if ok { "PASS" } else { "FAIL" });
            self.failed += usize::from(!ok);
        }
        fn shot(&mut self, name: &str) {
            self.shots += 1;
            let file = self.out.join(format!("{:02}-{name}.png", self.shots));
            shot(&self.window, &file);
        }
        fn now(&self, cx: &mut AsyncApp) -> Board {
            let page = self.page.clone();
            cx.update(|cx| snapshot::board(&page, cx))
                .unwrap_or_else(|why| panic!("frames do not run: {why}"))
        }
        /// Where a point of a frame is in the window.
        fn spot(&self, at: (f64, f64), x: f64, y: f64, cx: &mut AsyncApp) -> (f64, f64) {
            let [vx, vy, z] = self.now(cx).view;
            let content = self.window.contentView().unwrap();
            let web = web_view(&content).expect("the web view");
            let area = web.convertRect_toView(web.bounds(), None);
            let top = content.frame().size.height - area.origin.y - area.size.height;
            (
                area.origin.x + vx + (at.0 + x) * z,
                top + vy + (at.1 + y) * z,
            )
        }
        async fn click(&self, (x, y): (f64, f64), clicks: isize, cx: &mut AsyncApp) {
            mouse(&self.window, NSEventType::MouseMoved, x, y, 0);
            pause(cx, 60).await;
            for n in 1..=clicks {
                mouse(&self.window, NSEventType::LeftMouseDown, x, y, n);
                mouse(&self.window, NSEventType::LeftMouseUp, x, y, n);
            }
            pause(cx, 350).await;
        }
        async fn drag(&self, from: (f64, f64), to: (f64, f64), cx: &mut AsyncApp) {
            mouse(&self.window, NSEventType::MouseMoved, from.0, from.1, 0);
            pause(cx, 60).await;
            mouse(&self.window, NSEventType::LeftMouseDown, from.0, from.1, 1);
            for step in 1..=8 {
                let part = f64::from(step) / 8.;
                mouse(
                    &self.window,
                    NSEventType::LeftMouseDragged,
                    from.0 + (to.0 - from.0) * part,
                    from.1 + (to.1 - from.1) * part,
                    1,
                );
                pause(cx, 20).await;
            }
            pause(cx, 60).await;
        }
        async fn drop_at(&self, at: (f64, f64), cx: &mut AsyncApp) {
            mouse(&self.window, NSEventType::LeftMouseUp, at.0, at.1, 1);
            pause(cx, 350).await;
        }
        async fn until(
            &mut self,
            what: &str,
            done: impl Fn(&Board, &MySpace) -> bool,
            cx: &mut AsyncApp,
        ) {
            let began = Instant::now();
            loop {
                let now = self.now(cx);
                if done(&now, &self.space) {
                    let ms = began.elapsed().as_millis();
                    return self.check(&format!("{what} ({ms} ms)"), true);
                }
                if began.elapsed() > Duration::from_secs(8) {
                    println!(
                        "INFO  view {:?} picked {:?} {:?} error {:?} problems {:?}",
                        now.view, now.frames, now.place, now.error, now.problems
                    );
                    println!("INFO  file: {}", self.space.read(LIST));
                    return self.check(what, false);
                }
                pause(cx, 30).await;
            }
        }
        fn type_text(&self, text: &str) {
            for c in text.chars() {
                key(&self.window, &c.to_string(), 0, false);
            }
        }

        /// The windows of the app beside the page's own.
        fn others(&self) -> Vec<Retained<NSWindow>> {
            let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
            let windows = app.windows().to_vec().into_iter();
            windows
                .filter(|w| w.isVisible() && w.windowNumber() != self.window.windowNumber())
                .collect()
        }
        /// Clicks Present, and answers the window of the show. It is all but unseen, so the user
        /// goes on working; pictures of it take a moment each.
        async fn present(&mut self, cx: &mut AsyncApp) -> Option<Retained<NSWindow>> {
            self.click((1118., 22.), 1, cx).await;
            let began = Instant::now();
            loop {
                if let Some(show) = self.others().into_iter().next() {
                    show.setIgnoresMouseEvents(true);
                    // Above the user's windows, or macOS takes it for one nobody sees, and WebKit
                    // stops drawing. All but clear if that is enough, else in full.
                    // On every Space, whichever the user has on that display now.
                    show.setCollectionBehavior(
                        objc2_app_kit::NSWindowCollectionBehavior::CanJoinAllSpaces
                            | objc2_app_kit::NSWindowCollectionBehavior::FullScreenAuxiliary,
                    );
                    show.setLevel(25);
                    show.setAlphaValue(0.02);
                    pause(cx, 900).await;
                    let clear = seen(&show);
                    println!("INFO  all but clear, the show counts as seen: {clear}");
                    self.dim = if clear { 0.02 } else { 1. };
                    show.setAlphaValue(self.dim);
                    pause(cx, 900).await;
                    println!("INFO  now it counts as seen: {}", seen(&show));
                    return Some(show);
                }
                if began.elapsed() > Duration::from_secs(4) {
                    self.check("the show opens", false);
                    return None;
                }
                pause(cx, 5).await;
            }
        }
        async fn shot_of(&mut self, show: &NSWindow, name: &str, cx: &mut AsyncApp) {
            show.setAlphaValue(1.);
            pause(cx, 250).await;
            println!("INFO  {name}: the show counts as seen: {}", seen(show));
            self.shots += 1;
            shot(
                show,
                &self.out.join(format!("{:02}-{name}.png", self.shots)),
            );
            show.setAlphaValue(self.dim);
        }
        async fn is_on(&mut self, what: &str, slide: &'static str, cx: &mut AsyncApp) {
            self.until(
                what,
                move |now, _| now.frames.first().is_some_and(|f| f.ends_with(slide)),
                cx,
            )
            .await;
        }

        /// Clicks the button until the slide hangs: macOS may keep the first click for itself.
        async fn hang_it(&mut self, show: &NSWindow, cx: &mut AsyncApp) -> i32 {
            show.makeKeyWindow();
            pause(cx, 300).await;
            let pid = process_of(show);
            let mut hung = false;
            for _ in 0..4 {
                hang(show);
                pause(cx, 400).await;
                let answer = note_of(show);
                pause(cx, 500).await;
                hung = answer.borrow().is_none();
                if hung {
                    break;
                }
            }
            println!("INFO  process {pid}, share {:?}", share(pid));
            self.check("the slide hangs", hung);
            pid
        }

        async fn gone(&mut self, what: &str, pid: i32, cx: &mut AsyncApp) {
            let began = Instant::now();
            while share(pid).is_some() && began.elapsed() < Duration::from_secs(15) {
                pause(cx, 250).await;
            }
            let ms = began.elapsed().as_millis();
            println!("INFO  process {pid}, share {:?}", share(pid));
            self.check(&format!("{what} ({ms} ms)"), share(pid).is_none());
        }

        /// Only what happens to a slide that hangs.
        async fn hanging(&mut self, cx: &mut AsyncApp) {
            self.until(
                "one slide runs",
                |now, _| now.started == 1 && !now.starting,
                cx,
            )
            .await;
            pause(cx, 1500).await;
            self.click((500., 23.), 1, cx).await;

            let locked = std::process::Command::new("/bin/sh")
                .args(["-c", "ioreg -n Root -d1 | grep IOConsoleLocked"])
                .output()
                .unwrap();
            println!("INFO  {}", String::from_utf8_lossy(&locked.stdout).trim());

            // One that does not hang.
            let Some(show) = self.present(cx).await else {
                return;
            };
            let pid = process_of(&show);
            let web = {
                let web = web_view(&show.contentView().unwrap()).unwrap();
                objc2::rc::Weak::from_retained(&web)
            };
            key(&show, "\u{1b}", 53, false);
            pause(cx, 1500).await;
            self.check("esc ends the show", self.others().is_empty());
            drop(show);
            pause(cx, 1500).await;
            println!(
                "INFO  after a show that went well its view is gone: {}, its process's share: {:?}",
                web.load().is_none(),
                share(pid)
            );

            // One that does, until it is replaced.
            self.click((110., 505.), 1, cx).await;
            self.is_on("the last slide", NAMES[4], cx).await;
            let Some(show) = self.present(cx).await else {
                return;
            };
            let pid = self.hang_it(&show, cx).await;
            let began = Instant::now();
            let mut noted = false;
            while began.elapsed() < Duration::from_secs(45) && !noted {
                pause(cx, 1000).await;
                let note = note_of(&show);
                pause(cx, 200).await;
                let note = note.borrow().clone();
                println!(
                    "INFO  {:.0} s: seen {}, on the active Space {}, share {:?}, the board says {note:?}",
                    began.elapsed().as_secs_f32(),
                    seen(&show),
                    show.isOnActiveSpace(),
                    share(pid),
                );
                noted = note.is_some_and(|note| note.contains("never ends"));
            }
            self.check(
                &format!(
                    "the slide that hangs is replaced by a note ({:.0} s)",
                    began.elapsed().as_secs_f32()
                ),
                noted,
            );
            self.gone("the process that hung is gone", pid, cx).await;
            self.shot_of(&show, "show-hung", cx).await;
            key(&show, "\u{f702}", 123, false);
            self.is_on("the show goes on", NAMES[2], cx).await;
            pause(cx, 900).await;
            self.shot_of(&show, "show-after-hung", cx).await;
            key(&show, "\u{1b}", 53, false);
            pause(cx, 700).await;
            self.check("esc ends the show", self.others().is_empty());
            drop(show);

            // One that does, until the speaker ends the show.
            self.click((110., 505.), 1, cx).await;
            self.is_on("the last slide again", NAMES[4], cx).await;
            let Some(show) = self.present(cx).await else {
                return;
            };
            let pid = self.hang_it(&show, cx).await;
            key(&show, "\u{1b}", 53, false);
            pause(cx, 900).await;
            self.check(
                "esc ends the show while a slide hangs",
                self.others().is_empty(),
            );
            drop(show);
            self.gone("its process is gone too", pid, cx).await;
        }

        async fn everything(&mut self, cx: &mut AsyncApp) {
            self.until(
                "one slide runs",
                |now, _| now.started == 1 && !now.starting,
                cx,
            )
            .await;
            pause(cx, 2500).await;
            // macOS keeps a window's first click for bringing it forward.
            self.click((500., 23.), 1, cx).await;
            self.shot("deck");
            println!(
                "INFO  problems at the start: {:?} {:?}",
                self.now(cx).problems,
                self.now(cx).error
            );

            // The list and the keys.
            self.click((110., 205.), 1, cx).await;
            self.is_on("a click in the list shows the slide", NAMES[1], cx)
                .await;
            pause(cx, 900).await;
            self.shot("second");
            key(&self.window, "\u{f701}", 125, false);
            self.is_on("the down key shows the next", NAMES[2], cx)
                .await;
            pause(cx, 1200).await;
            self.shot("chart");

            // An element is picked with one click and moves with a drag; its panel opens.
            self.click((110., 205.), 1, cx).await;
            self.is_on("back to the second", NAMES[1], cx).await;
            pause(cx, 500).await;
            let title = self.spot((0., 0.), 300., 180., cx);
            self.click(title, 1, cx).await;
            self.until(
                "an element is picked",
                |now, _| now.place.as_deref().is_some_and(|p| p.starts_with("<h1")),
                cx,
            )
            .await;
            pause(cx, 700).await;
            self.shot("picked");
            let title = self.spot((0., 0.), 300., 180., cx);
            self.click(title, 2, cx).await;
            pause(cx, 300).await;
            key(&self.window, "a", 0, true);
            self.type_text("Vi sao luc nay");
            key(&self.window, "\u{1b}", 53, false);
            self.until(
                "what was written goes into the slide",
                |_, s| s.read(SECOND).contains(">Vi sao luc nay</h1>"),
                cx,
            )
            .await;
            pause(cx, 1300).await;
            self.shot("written");

            // Notes, order, skipping.
            self.click((640., 770.), 1, cx).await;
            self.type_text("Ba y thoi");
            self.until(
                "the notes are saved",
                |_, s| s.read(LIST).contains("Ba y thoi"),
                cx,
            )
            .await;
            self.drag((110., 105.), (110., 305.), cx).await;
            self.shot("dragging");
            self.drop_at((110., 305.), cx).await;
            self.until(
                "a dragged slide has its new place",
                |_, s| {
                    let list = s.read(LIST);
                    list.find(NAMES[0]) > list.find(NAMES[2]) && list.find(NAMES[0]).is_some()
                },
                cx,
            )
            .await;
            pause(cx, 400).await;
            self.shot("dragged");
            key(&self.window, "z", 6, true);
            self.until(
                "⌘Z puts it back",
                |_, s| {
                    let list = s.read(LIST);
                    list.find(NAMES[0]) < list.find(NAMES[1])
                },
                cx,
            )
            .await;
            self.click((WIDE - 30., 22.), 1, cx).await;
            pause(cx, 400).await;
            self.shot("menu");
            key(&self.window, "\u{1b}", 53, false);
            pause(cx, 300).await;

            // The PDF: every slide but the skipped one.
            let began = Instant::now();
            let pdf = cx.update(|cx| snapshot::draw_deck(&self.page, cx));
            match pdf {
                Some(pdf) => match pdf.await {
                    Ok(Ok(pdf)) => {
                        std::fs::write(self.out.join("deck.pdf"), &pdf).unwrap();
                        self.check(
                            &format!(
                                "a PDF of {} bytes ({} ms)",
                                pdf.len(),
                                began.elapsed().as_millis()
                            ),
                            true,
                        );
                    }
                    other => self.check(&format!("a PDF: {other:?}"), false),
                },
                None => self.check("all slides are read for the PDF", false),
            }

            // The show.
            self.click((110., 105.), 1, cx).await;
            self.is_on("the first slide", NAMES[0], cx).await;
            let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
            let options = app.presentationOptions();
            let Some(show) = self.present(cx).await else {
                return;
            };
            let screen = show.screen().expect("a screen").frame();
            println!(
                "INFO  the show is {:?} on a screen of {:?}, {} screens, level {}",
                show.frame(),
                screen,
                objc2_app_kit::NSScreen::screens(MainThreadMarker::new().unwrap()).count(),
                show.level()
            );
            self.check(
                "it covers the screen, without a title bar",
                show.frame() == screen && show.styleMask() == NSWindowStyleMask::Borderless,
            );
            self.shot_of(&show, "show", cx).await;
            self.shot("while-showing");
            key(&show, "\u{f703}", 124, false);
            self.is_on(
                "the right key turns to the second, and the page goes along",
                NAMES[1],
                cx,
            )
            .await;
            key(&show, " ", 49, false);
            self.is_on("space turns to the third", NAMES[2], cx).await;
            pause(cx, 1500).await;
            self.shot_of(&show, "show-chart", cx).await;
            key(&show, "\u{f703}", 124, false);
            self.is_on("the skipped slide is skipped", NAMES[4], cx)
                .await;
            key(&show, "\u{f703}", 124, false);
            pause(cx, 300).await;
            self.is_on("after the last there is no more", NAMES[4], cx)
                .await;
            self.click((110., 205.), 1, cx).await;
            pause(cx, 900).await;
            self.is_on("a slide picked in the list", NAMES[1], cx).await;
            self.shot_of(&show, "show-picked", cx).await;
            let height = show.frame().size.height;
            mouse(&show, NSEventType::LeftMouseDown, 200., height / 2., 1);
            mouse(&show, NSEventType::LeftMouseUp, 200., height / 2., 1);
            self.is_on("a click on the slide turns to the next", NAMES[2], cx)
                .await;

            // Covered by another window it is not drawn, and catches up once it is seen again.
            show.orderOut(None);
            pause(cx, 1500).await;
            println!("INFO  covered, the show counts as seen: {}", seen(&show));
            key(&show, "\u{f702}", 123, false);
            self.is_on("a key turns it while it is covered", NAMES[1], cx)
                .await;
            show.orderFrontRegardless();
            self.shot_of(&show, "show-uncovered", cx).await;
            pause(cx, 1000).await;
            self.shot_of(&show, "show-uncovered-later", cx).await;

            // A slide that hangs is left out, and the show goes on.
            key(&show, "\u{f72b}", 119, false);
            self.is_on("the end key goes to the last", NAMES[4], cx)
                .await;
            show.makeKeyWindow();
            pause(cx, 700).await;
            hang(&show);
            pause(cx, 13_500).await;
            self.shot_of(&show, "show-hung", cx).await;
            key(&show, "\u{f702}", 123, false);
            self.is_on("after a slide that hangs the show goes on", NAMES[2], cx)
                .await;
            key(&show, "\u{1b}", 53, false);
            pause(cx, 700).await;
            self.check("esc ends the show", self.others().is_empty());
            self.check(
                "the menu bar and the Dock are as before",
                app.presentationOptions() == options,
            );
            drop(show);
            pause(cx, 400).await;
            self.shot("after-the-show");

            // Esc ends it while a slide hangs, too.
            self.click((110., 505.), 1, cx).await;
            self.is_on("the last slide", NAMES[4], cx).await;
            let Some(show) = self.present(cx).await else {
                return;
            };
            hang(&show);
            pause(cx, 300).await;
            key(&show, "\u{1b}", 53, false);
            pause(cx, 900).await;
            self.check(
                "esc ends the show while a slide hangs",
                self.others().is_empty(),
            );

            println!(
                "INFO  problems now: {:?} {:?}",
                self.now(cx).problems,
                self.now(cx).error
            );
            cx.update(|cx| {
                let state = cx.global::<Held>().0.clone();
                state.update(cx, |state, cx| {
                    state.set_appearance(theme::AppearancePreference::Light, None, cx);
                });
            });
            pause(cx, 900).await;
            self.click((110., 205.), 1, cx).await;
            pause(cx, 900).await;
            self.shot("light");
        }
    }

    const NAMES: [&str; 5] = [
        "Mở đầu.html",
        "Vì sao.html",
        "Số liệu.html",
        "Phụ lục.html",
        "Việc tiếp.html",
    ];
    const SECOND: &str = "Ra mắt.slides/Vì sao.html";
    const LIST: &str = "Ra mắt.slides/slides.json";

    const LOOK: &str = r##":root {
  --ink: #17181c;
  --muted: #5b5e68;
  --accent: #4f46e5;
  --ground: #ffffff;
}
* { box-sizing: border-box }
body { margin: 0; width: 1920px; height: 1080px; padding: 120px 140px; background: var(--ground); color: var(--ink); font: 40px/1.45 -apple-system, sans-serif; display: flex; flex-direction: column; gap: 72px }
.title { margin: 0; font-size: 88px; line-height: 1.1; letter-spacing: -0.02em }
.body { margin: 0; color: var(--muted) }
.cards { display: grid; grid-template-columns: repeat(3, 1fr); gap: 40px }
.card { padding: 48px; border-radius: 28px; background: #f1f1fe; height: 420px }
.card b { display: block; font-size: 64px; color: var(--accent); margin-bottom: 24px }
"##;

    fn page_of(body: &str) -> String {
        format!(
            "<!doctype html>\n<html lang=\"vi\">\n<head>\n<meta charset=\"utf-8\">\n<link rel=\"stylesheet\" href=\"../design/look.css\">\n</head>\n{body}\n</html>\n"
        )
    }

    fn slides() -> [String; 5] {
        [
            page_of(
                "<body style=\"background: linear-gradient(135deg, #312e81, #4f46e5); color: #fff; justify-content: center; gap: 32px\">\n<h1 class=\"title\" style=\"font-size: 136px\">Ra mắt mùa xuân</h1>\n<p class=\"body\" style=\"color: #c7d2fe\">Kế hoạch cho ba tháng tới</p>\n</body>",
            ),
            page_of(
                "<body>\n<h1 class=\"title\">Vì sao là lúc này</h1>\n<div class=\"cards\">\n<div class=\"card\"><b>1</b>Người dùng hỏi mỗi tuần</div>\n<div class=\"card\"><b>2</b>Bản thử đã chạy ổn</div>\n<div class=\"card\"><b>3</b>Đội đã đủ người</div>\n</div>\n</body>",
            ),
            page_of(
                "<style>.bars { display: flex; align-items: end; gap: 48px; height: 560px } .bars i { flex: 1; border-radius: 20px 20px 0 0; background: #c7d2fe; height: 0; transition: height .6s ease-out } .bars i:last-child { background: var(--accent) } .on i { height: var(--h) }</style>\n<body>\n<h1 class=\"title\">Lượt dùng tăng mỗi tháng</h1>\n<div class=\"bars\"><i style=\"--h: 28%\"></i><i style=\"--h: 41%\"></i><i style=\"--h: 55%\"></i><i style=\"--h: 72%\"></i><i style=\"--h: 96%\"></i></div>\n<script>setTimeout(() => document.querySelector('.bars').classList.add('on'), 100)</script>\n</body>",
            ),
            page_of(
                "<body>\n<h1 class=\"title\">Phụ lục</h1>\n<p class=\"body\">Chỉ mở khi có ai hỏi</p>\n</body>",
            ),
            page_of(
                "<body>\n<h1 class=\"title\">Việc tiếp theo</h1>\n<p class=\"body\">Chốt nội dung, mời người dùng thử, rồi mở cho tất cả.</p>\n<button style=\"position: absolute; left: 140px; top: 900px; width: 300px; height: 80px\" onclick=\"setTimeout(() => { while (true); })\">Treo</button>\n</body>",
            ),
        ]
    }

    pub fn run() {
        let out = PathBuf::from(std::env::args().nth(1).expect("a folder for the pictures"));
        std::fs::create_dir_all(&out).unwrap();
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(170));
            println!("FAIL  still running after 170 s");
            std::process::exit(2);
        });
        let space = Arc::new(MySpace::link());
        let deck = space.root.join("Ra mắt.slides");
        std::fs::create_dir_all(&deck).unwrap();
        std::fs::create_dir_all(space.root.join("design")).unwrap();
        std::fs::write(space.root.join("design/look.css"), LOOK).unwrap();
        for (name, text) in NAMES.iter().zip(slides()) {
            std::fs::write(deck.join(name), text).unwrap();
        }
        let list = format!(
            "{{ \"slides\": [{{ \"file\": \"{}\", \"notes\": \"Chào mọi người, nói vì sao dời sang mùa xuân.\" }}, \"{}\", \"{}\", {{ \"file\": \"{}\", \"skip\": true }}, \"{}\"] }}",
            NAMES[0], NAMES[1], NAMES[2], NAMES[3], NAMES[4]
        );
        std::fs::write(deck.join("slides.json"), list).unwrap();
        let app = gpui_platform::application().with_assets(RushAssets);
        app.run(move |cx: &mut App| {
            fonts::register_fonts(cx).unwrap();
            gpui_component::init(cx);
            markdown_editor::init(cx);
            theme::init_theme(cx);
            cx.bind_keys(app_menu::key_bindings());
            cx.bind_keys([gpui::KeyBinding::new(
                "escape",
                app_menu::EndShow,
                Some(app_menu::SHOW),
            )]);
            cx.on_action(|_: &app_menu::CloseWindow, cx| cx.set_global(Closed));
            let api = space.api.clone();
            let state = cx.new(|_| {
                let mut state = AppState::new_idle();
                state.api = Some(api);
                state
            });
            cx.set_global(Held(state.clone()));
            let bounds = Bounds::new(
                point(px(60.), px(60.)),
                size(px(WIDE as f32), px(HIGH as f32)),
            );
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    appears_transparent: true,
                    ..Default::default()
                }),
                ..Default::default()
            };
            let mut opened = None;
            cx.open_window(options, |window, cx| {
                let place = (MySpace::ID, "Ra mắt.slides");
                let page = snapshot::page(&state, place, FileKind::Slides, window, cx);
                opened = Some(page.clone());
                cx.new(|cx| gpui_component::Root::new(page, window, cx))
            })
            .unwrap();
            let page = opened.unwrap();
            cx.spawn(async move |cx| {
                pause(cx, 600).await;
                let mtm = MainThreadMarker::new().unwrap();
                let window = NSApplication::sharedApplication(mtm)
                    .windows()
                    .to_vec()
                    .into_iter()
                    .find(|window| window.isVisible())
                    .expect("the window is open");
                // Above the user's own windows, and out of the way of their pointer.
                window.setLevel(3);
                window.setIgnoresMouseEvents(true);
                window.orderFrontRegardless();
                act_as_key(&window);
                let mut run = Run {
                    dim: 1.,
                    page,
                    space,
                    window,
                    out,
                    failed: 0,
                    shots: 0,
                };
                if std::env::var_os("ONLY_HANG").is_some() {
                    run.hanging(cx).await;
                } else {
                    run.everything(cx).await;
                }
                println!("DONE  {} failed", run.failed);
                std::process::exit(i32::from(run.failed > 0));
            })
            .detach();
        });
    }
}

fn main() {
    #[cfg(target_os = "macos")]
    my_space::in_own_home(native::run);
}
