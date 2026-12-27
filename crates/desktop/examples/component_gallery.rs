//! Interactive component review, isolated from saved accounts, preferences and server state.
//! Run with `cargo run --example component_gallery`.
mod gallery;
use gpui::{AppContext as _, Bounds, Styled as _, WindowBounds, WindowOptions, px, size};
use gpui_component::Root;
use rushdino_desktop::{app_menu, assets::RushAssets, fonts, theme};

fn main() {
    gpui_platform::application()
        .with_assets(RushAssets)
        .run(|cx| {
            fonts::register_fonts(cx).expect("load desktop fonts");
            gpui_component::init(cx);
            theme::init_theme(cx);
            app_menu::init(cx);
            let bounds = Bounds::centered(None, size(px(980.), px(740.)), cx);
            let check =
                cfg!(target_os = "macos") && std::env::args().any(|arg| arg == "--check-toolbar");
            let mut gallery = None;
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        window_min_size: Some(size(px(800.), px(540.))),
                        ..Default::default()
                    },
                    |window, cx| {
                        window.set_window_title("RushDino — Component gallery");
                        rushdino_desktop::vibrancy::enable(window, cx);
                        if check {
                            theme::apply_appearance(
                                theme::AppearancePreference::Light,
                                Some(window),
                                cx,
                            );
                        }
                        let page = cx
                            .new(|cx| gallery::Gallery::new(if check { 6 } else { 0 }, window, cx));
                        gallery = Some(page.clone());
                        cx.new(|cx| {
                            Root::new(page, window, cx)
                                .bg(gpui::transparent_black())
                                .font_weight(fonts::UI_BODY_WEIGHT)
                                .font_features(fonts::ui_font_features())
                        })
                    },
                )
                .expect("open gallery");
            cx.activate(true);
            #[cfg(target_os = "macos")]
            if check {
                let actions = std::rc::Rc::new(std::cell::Cell::new(0));
                let auxiliary: gpui::AnyWindowHandle = cx
                    .open_window(
                        WindowOptions {
                            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                                None,
                                size(px(360.), px(160.)),
                                cx,
                            ))),
                            window_background: gpui::WindowBackgroundAppearance::Transparent,
                            ..Default::default()
                        },
                        |window, cx| {
                            let page = cx.new(|cx| AuxiliaryToolbar {
                                focus: cx.focus_handle(),
                                actions: actions.clone(),
                            });
                            cx.new(|cx| Root::new(page, window, cx).bg(gpui::transparent_black()))
                        },
                    )
                    .expect("secondary toolbar window")
                    .into();
                cx.spawn(async move |cx| {
                    let gallery = gallery.expect("gallery created");
                    for step in 0..3 {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(450))
                            .await;
                        auxiliary
                            .update(cx, |_, window, cx| {
                                check_auxiliary(window, step < 2);
                                use gpui::{
                                    MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, point,
                                };
                                let room = window.viewport_size();
                                let position = point(room.width / 2., room.height - px(36.));
                                match step {
                                    0 => {
                                        window.dispatch_event(
                                            PlatformInput::MouseMove(gpui::MouseMoveEvent {
                                                position,
                                                pressed_button: None,
                                                modifiers: Default::default(),
                                            }),
                                            cx,
                                        );
                                        window.dispatch_event(
                                            PlatformInput::MouseDown(MouseDownEvent {
                                                button: MouseButton::Left,
                                                position,
                                                click_count: 1,
                                                first_mouse: false,
                                                modifiers: Default::default(),
                                            }),
                                            cx,
                                        );
                                    }
                                    1 => {
                                        window.dispatch_event(
                                            PlatformInput::MouseUp(MouseUpEvent {
                                                button: MouseButton::Left,
                                                position,
                                                click_count: 1,
                                                modifiers: Default::default(),
                                            }),
                                            cx,
                                        );
                                        assert_eq!(actions.get(), 1, "dock receives pointer input");
                                        window.dispatch_keystroke(
                                            gpui::Keystroke::parse("enter").unwrap(),
                                            cx,
                                        );
                                        assert_eq!(actions.get(), 2, "dock retains keyboard focus");
                                        window.refresh();
                                    }
                                    _ => window.remove_window(),
                                }
                            })
                            .expect("secondary toolbar");
                        handle
                            .update(cx, |_, window, cx| {
                                check_toolbar(window, cx, step != 2);
                                match step {
                                    0 => {
                                        theme::apply_appearance(
                                            theme::AppearancePreference::Dark,
                                            Some(window),
                                            cx,
                                        );
                                        window.refresh();
                                    }
                                    1 => gallery.update(cx, |page, cx| {
                                        page.page = 0;
                                        cx.notify();
                                    }),
                                    _ => cx.quit(),
                                }
                            })
                            .expect("gallery window");
                    }
                })
                .detach();
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (handle, gallery);
        });
}

/// Live AppKit check: offscreen GPUI snapshots only contain the fallback controls.
#[cfg(target_os = "macos")]
fn check_toolbar(window: &gpui::Window, cx: &gpui::App, visible: bool) {
    use objc2_app_kit::NSGlassEffectView;
    let native = rushdino_desktop::glass::native_window(window).expect("native window");
    let root = native.contentView().expect("content view");
    let mut count = 0;
    let mut tinted = 0;
    let mut row_y = None;
    for layer in root.subviews().iter() {
        for child in layer.subviews().iter() {
            if let Some(glass) = child.downcast_ref::<NSGlassEffectView>() {
                let rect = glass.frame();
                println!("toolbar glass {rect:?}");
                assert!(rect.size.width > 0.);
                assert_eq!(rect.size.height, f64::from(theme::TOOLBAR_HEIGHT));
                assert_eq!(
                    *row_y.get_or_insert(rect.origin.y),
                    rect.origin.y,
                    "toolbar controls must share a centre line"
                );
                count += 1;
                tinted += usize::from(glass.tintColor().is_some());
            }
        }
    }
    assert!(
        theme::RushTheme::global(cx).native_toolbar,
        "requires Liquid Glass"
    );
    println!("toolbar visible={visible}, count={count}, tinted={tinted}");
    assert_eq!(
        (count, tinted),
        if visible { (5, 1) } else { (0, 0) },
        "segments, search, icon group, action and primary"
    );
}

#[cfg(target_os = "macos")]
struct AuxiliaryToolbar {
    focus: gpui::FocusHandle,
    actions: std::rc::Rc<std::cell::Cell<usize>>,
}

#[cfg(target_os = "macos")]
impl gpui::Render for AuxiliaryToolbar {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{
            InteractiveElement as _, IntoElement as _, ParentElement as _,
            StatefulInteractiveElement as _, div,
        };
        let control = div()
            .id("dock-input")
            .w(px(80.))
            .h(px(28.))
            .track_focus(&self.focus)
            .on_click(cx.listener(|this, _, window, cx| {
                this.focus.focus(window, cx);
                this.actions.set(1);
            }))
            .on_key_down(cx.listener(|this, key: &gpui::KeyDownEvent, _, cx| {
                if key.keystroke.key == "enter" {
                    this.actions.set(2);
                    cx.notify();
                }
            }))
            .child("Test dock");
        let rush = theme::RushTheme::global(cx);
        theme::toolbar_page(gpui_component::v_flex().size_full(), rush)
            .child(
                div()
                    .mt_8()
                    .h(px(20.))
                    .overflow_hidden()
                    .child(theme::toolbar_navigation(
                        gpui_component::h_flex().items_center().child("Folder"),
                        rush,
                    )),
            )
            .children(
                (self.actions.get() < 2).then(|| theme::dock([control.into_any_element()], rush)),
            )
    }
}

#[cfg(target_os = "macos")]
fn check_auxiliary(window: &gpui::Window, visible: bool) {
    use objc2_app_kit::NSGlassEffectView;
    let native = rushdino_desktop::glass::native_window(window).expect("secondary window");
    let mut found = 0;
    let mut docks = 0;
    for layer in native.contentView().unwrap().subviews().iter() {
        for clip in layer.subviews().iter() {
            if let Some(sheet) = clip.downcast_ref::<NSGlassEffectView>() {
                let frame = layer.frame();
                assert_eq!(frame.origin.y, 16., "bottom inset");
                assert_eq!(frame.size, sheet.frame().size, "dock must not be clipped");
                assert_eq!(
                    frame.origin.x + frame.size.width / 2.,
                    f64::from(window.viewport_size().width) / 2.,
                    "dock stays centred"
                );
                assert_eq!(sheet.frame().size.height, 40.);
                assert_eq!(sheet.cornerRadius(), 20.);
                assert!(!layer.isHidden());
                docks += 1;
            }
            for child in clip.subviews().iter() {
                if let Some(sheet) = child.downcast_ref::<NSGlassEffectView>() {
                    assert_eq!(clip.frame().size.height, 20.);
                    assert_eq!(sheet.frame().size.height, f64::from(theme::TOOLBAR_HEIGHT));
                    found += 1;
                }
            }
        }
    }
    assert_eq!(docks, usize::from(visible), "native floating dock");
    assert_eq!(found, 1, "the secondary window has its own clipped glass");
}
