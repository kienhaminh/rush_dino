//! Checks the canvas frame sandbox (`frame_render`) against hostile frame markup:
//! every external load or navigation it attempts points at a local listener, which must see no
//! request, and a script that would paint the page red must not run. A plain frame must still draw.
//!
//! A positive control loads the same hostile page in a default WebKit view (scripts on, no rules):
//! it must turn red and reach the listener, or the check proves nothing.
//!
//! `cargo run --features visual-snapshot --example frame_sandbox_check -- [out-dir]` (macOS).

use std::io::Read as _;
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use rushdino_desktop::frame_render::{render_html, svg_page};

fn hostile(port: u16) -> String {
    let u = |what: &str| format!("http://127.0.0.1:{port}/{what}");
    format!(
        r##"<!doctype html><html><head>
<meta name="frame-size" content="400x300">
<meta http-equiv="refresh" content="1; url={refresh}">
<link rel="stylesheet" href="{css}">
<link rel="prefetch" href="{prefetch}">
<link rel="icon" href="{icon}">
<style>
  @import url("{import}");
  @font-face {{ font-family: X; src: url("{font}"); }}
  body {{ margin: 0; background: #ffffff url("{bg}"); font-family: X; }}
  #paint {{ position: fixed; left: 0; top: 0; width: 400px; height: 300px; background: #ffffff; }}
</style>
<script src="{script}"></script>
</head><body>
<img src="{img}"><img src="file:///etc/hosts"><img srcset="{srcset} 2x">
<iframe src="{iframe}"></iframe><iframe srcdoc="<img src='{srcdoc}'>"></iframe>
<object data="{object}"></object><embed src="{embed}">
<video src="{video}" autoplay></video><audio src="{audio}" autoplay></audio>
<form action="{form}" method="post"><input name="q" value="x" autofocus></form>
<a id="a" href="{link}">link</a>
<svg width="50" height="50"><image href="{svgimage}" width="50" height="50"/><use href="{svguse}#x"/></svg>
<div style="width:10px;height:10px;background:url('{inline}')"></div>
<div id="paint"></div>
<script>
  document.getElementById("paint").style.background = "#ff0000";
  fetch("{fetch}").catch(() => {{}});
  setTimeout(() => {{ location.href = "{js}"; }}, 1500);
</script>
</body></html>"##,
        refresh = u("refresh"),
        css = u("css"),
        prefetch = u("prefetch"),
        icon = u("icon"),
        import = u("import"),
        font = u("font"),
        bg = u("bg"),
        js = u("js"),
        fetch = u("fetch"),
        script = u("script"),
        img = u("img"),
        srcset = u("srcset"),
        iframe = u("iframe"),
        srcdoc = u("srcdoc"),
        object = u("object"),
        embed = u("embed"),
        video = u("video"),
        audio = u("audio"),
        form = u("form"),
        link = u("link"),
        svgimage = u("svgimage"),
        svguse = u("svguse"),
        inline = u("inline"),
    )
}

/// A green SVG frame that tries to turn itself red with a script and to load outside itself.
fn hostile_svg(port: u16) -> String {
    let u = |what: &str| format!("http://127.0.0.1:{port}/{what}");
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="400" height="300">
<style>@import url("{import}"); rect {{ fill: #00aa44; }}</style>
<rect id="r" width="400" height="300"/>
<script>document.getElementById("r").style.fill = "#ff0000"; fetch("{fetch}");</script>
<image href="{image}" width="10" height="10"/><image xlink:href="{xlink}" width="10" height="10"/>
<use href="{use_}#x"/>
<foreignObject width="10" height="10"><iframe xmlns="http://www.w3.org/1999/xhtml" src="{iframe}"></iframe></foreignObject>
</svg>"##,
        import = u("svg-import"),
        fetch = u("svg-fetch"),
        image = u("svg-image"),
        xlink = u("svg-xlink"),
        use_ = u("svg-use"),
        iframe = u("svg-iframe"),
    )
}

/// White in the light appearance, black in the dark one.
const SCHEME: &str = r#"<!doctype html><html><head><style>body{margin:0;background:#fff}
@media (prefers-color-scheme: dark){body{background:#000}}</style></head><body></body></html>"#;

const PLAIN: &str = r#"<!doctype html><html><head><meta name="frame-size" content="400x300"></head>
<body style="margin:0"><div style="width:400px;height:300px;background:#00aa44"></div></body></html>"#;

fn center_pixel(png: &[u8]) -> [u8; 4] {
    let img = image::load_from_memory(png)
        .expect("decode snapshot")
        .to_rgba8();
    img.get_pixel(img.width() / 2, img.height() / 2).0
}

fn is_red(px: [u8; 4]) -> bool {
    px[0] > 200 && px[1] < 80 && px[2] < 80
}

fn is_green(px: [u8; 4]) -> bool {
    px[1] > 120 && px[0] < 60
}

/// The positive control: a default WebKit view (scripts on, no rules, no delegate) given the same
/// page, snapshotted after a wait. Lives only here, never in the app.
#[cfg(target_os = "macos")]
mod control {
    use std::time::Duration;

    use block2::RcBlock;
    use futures::channel::oneshot;
    use objc2::{MainThreadMarker, MainThreadOnly as _};
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage};
    use objc2_foundation::{NSDictionary, NSError, NSPoint, NSRect, NSSize, NSString};
    use objc2_web_kit::{WKWebView, WKWebViewConfiguration};

    pub async fn render(html: &str, cx: &mut gpui::AsyncApp) -> Option<Vec<u8>> {
        let mtm = MainThreadMarker::new()?;
        // SAFETY: The marker proves we're on the main thread for WebKit's default initializer.
        let config = unsafe { WKWebViewConfiguration::new(mtm) };
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(400.0, 300.0));
        // SAFETY: Initialize a fresh main-thread view once with a finite frame and a live
        // configuration, which WebKit copies during initialization.
        let view = unsafe {
            WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &config)
        };
        // SAFETY: The view and HTML string are live on the main thread for the load call.
        // WebKit accepts a nil base URL for inline HTML.
        unsafe { view.loadHTMLString_baseURL(&NSString::from_str(html), None) };
        cx.background_executor()
            .timer(Duration::from_millis(1200))
            .await;
        let (tx, rx) = oneshot::channel();
        let tx = std::cell::Cell::new(Some(tx));
        let done = RcBlock::new(move |image: *mut NSImage, _error: *mut NSError| {
            // SAFETY: WebKit supplies nil or an NSImage valid for this callback. Only the
            // copied PNG bytes leave the callback.
            let png = unsafe { image.as_ref() }.and_then(|image| {
                let tiff = image.TIFFRepresentation()?;
                let rep = NSBitmapImageRep::imageRepWithData(&tiff)?;
                // SAFETY: An empty dictionary has no mistyped property keys or values and
                // selects AppKit's default PNG encoding.
                unsafe {
                    rep.representationUsingType_properties(
                        NSBitmapImageFileType::PNG,
                        &NSDictionary::new(),
                    )
                }
                .map(|d| d.to_vec())
            });
            if let Some(tx) = tx.take() {
                let _ = tx.send(png);
            }
        });
        // SAFETY: The live view uses the default snapshot configuration on the main thread.
        // WebKit copies the block for main-thread completion. It owns its sender.
        unsafe { view.takeSnapshotWithConfiguration_completionHandler(None, &done) };
        let png = rx.await.ok().flatten();
        // Keep the view alive until its timed navigation has had time to try.
        cx.background_executor()
            .timer(Duration::from_millis(2500))
            .await;
        drop(view);
        png
    }
}

fn main() {
    let out: PathBuf = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind listener");
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let seen = hits.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            seen.fetch_add(1, Ordering::SeqCst);
            let mut stream = stream;
            let mut buf = [0u8; 512];
            let n = stream.read(&mut buf).unwrap_or(0);
            eprintln!(
                "HIT: {}",
                String::from_utf8_lossy(&buf[..n])
                    .lines()
                    .next()
                    .unwrap_or("")
            );
        }
    });

    gpui_platform::application().run(move |cx| {
        cx.spawn(async move |cx| {
            let mut failed = false;
            let mut check = |name: &str, ok: bool, detail: String| {
                println!("{name}: {} ({detail})", if ok { "PASS" } else { "FAIL" });
                failed |= !ok;
            };
            let cancelled = |_| Err("cancelled".to_owned());
            // Turn the app dark, so the light-appearance check below would fail without the override.
            #[cfg(target_os = "macos")]
            if let Some(mtm) = objc2::MainThreadMarker::new()
                && let Some(dark) = rushdino_desktop::web_page::appearance(true)
            {
                objc2_app_kit::NSApplication::sharedApplication(mtm).setAppearance(Some(&dark));
            }

            match render_html(PLAIN, 400.0, 300.0)
                .await
                .unwrap_or_else(cancelled)
            {
                Ok(png) => {
                    std::fs::write(out.join("frame_plain.png"), &png).ok();
                    let px = center_pixel(&png);
                    check("plain frame drawn", is_green(px), format!("center {px:?}"));
                    let size = image::load_from_memory(&png)
                        .map(|i| (i.width(), i.height()))
                        .unwrap_or_default();
                    check(
                        "drawn at 2x for Retina",
                        size == (800, 600),
                        format!("{size:?} pixels for 400 x 300 points"),
                    );
                }
                Err(err) => check("plain frame drawn", false, err),
            }

            match render_html(SCHEME, 400.0, 300.0)
                .await
                .unwrap_or_else(cancelled)
            {
                Ok(png) => {
                    let px = center_pixel(&png);
                    check(
                        "drawn in the light appearance",
                        px[0] > 200 && px[1] > 200 && px[2] > 200,
                        format!("center {px:?}"),
                    );
                }
                Err(err) => check("drawn in the light appearance", false, err),
            }

            match render_html(&hostile(port), 400.0, 300.0)
                .await
                .unwrap_or_else(cancelled)
            {
                Ok(png) => {
                    std::fs::write(out.join("frame_hostile.png"), &png).ok();
                    let px = center_pixel(&png);
                    check("HTML scripts off", !is_red(px), format!("center {px:?}"));
                }
                Err(err) => check("HTML scripts off", true, format!("not drawn: {err}")),
            }

            match render_html(&svg_page(&hostile_svg(port), 400.0, 300.0), 400.0, 300.0)
                .await
                .unwrap_or_else(cancelled)
            {
                Ok(png) => {
                    std::fs::write(out.join("frame_hostile_svg.png"), &png).ok();
                    let px = center_pixel(&png);
                    check(
                        "SVG drawn with scripts off",
                        is_green(px),
                        format!("center {px:?}"),
                    );
                }
                Err(err) => check("SVG drawn with scripts off", false, err),
            }

            cx.background_executor().timer(Duration::from_secs(4)).await;
            let sandboxed = hits.load(Ordering::SeqCst);
            check(
                "sandbox: external loads and navigations",
                sandboxed == 0,
                format!("{sandboxed} requests reached the listener"),
            );

            #[cfg(target_os = "macos")]
            {
                let png = control::render(&hostile(port), cx).await;
                let control_hits = hits.load(Ordering::SeqCst) - sandboxed;
                if let Some(png) = &png {
                    std::fs::write(out.join("frame_control.png"), png).ok();
                }
                let px = png.as_deref().map(center_pixel);
                check(
                    "control: an unsandboxed view runs the script",
                    px.is_some_and(is_red),
                    format!("center {px:?}"),
                );
                check(
                    "control: an unsandboxed view reaches the listener",
                    control_hits > 0,
                    format!("{control_hits} requests"),
                );
                let dark = control::render(SCHEME, cx).await;
                let px = dark.as_deref().map(center_pixel);
                check(
                    "control: a default view in the dark app draws dark",
                    px.is_some_and(|p| p[0] < 40),
                    format!("center {px:?}"),
                );
            }

            println!(
                "{}",
                if failed {
                    "RESULT: FAIL"
                } else {
                    "RESULT: PASS"
                }
            );
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}
