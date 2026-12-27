//! Native toolbar material behind GPUI. AppKit composites the opaque page and each glass
//! capsule below the Metal view. GPUI draws labels, selection and focus above them and owns
//! the hit targets, so a popover or dialog always covers both the control and its material.
use gpui::{App, Bounds, Global, Hsla, Pixels, Window};
use objc2::MainThreadOnly as _;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSAppearanceCustomization as _, NSColor, NSGlassEffectView, NSGlassEffectViewStyle, NSView,
    NSWindowOrderingMode,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use std::{cell::RefCell, collections::HashMap};

// Each window has its own Metal view, coordinate system and page background.
pub(crate) struct Planes {
    windows: RefCell<HashMap<gpui::WindowId, Plane>>,
    _closed: gpui::Subscription,
}
impl Global for Planes {}

struct Plane {
    view: Retained<NSView>,
    canvas: Retained<NSView>,
    background: std::cell::Cell<Option<Hsla>>,
}

impl Drop for Plane {
    fn drop(&mut self) {
        self.view.removeFromSuperview();
    }
}

fn color(value: Hsla) -> Retained<NSColor> {
    let c = value.to_rgb();
    NSColor::colorWithSRGBRed_green_blue_alpha(c.r.into(), c.g.into(), c.b.into(), c.a.into())
}

fn frame(bounds: Bounds<Pixels>, height: f64) -> NSRect {
    NSRect::new(
        NSPoint::new(bounds.left().into(), height - f64::from(bounds.bottom())),
        NSSize::new(bounds.size.width.into(), bounds.size.height.into()),
    )
}

pub(crate) fn enable(window: &Window, enabled: bool, cx: &mut App) {
    if cx.has_global::<Planes>() {
        cx.remove_global::<Planes>();
    }
    if enabled && let Some(plane) = attach(window) {
        let closed = cx.on_window_closed(|cx, id| {
            if let Some(planes) = cx.try_global::<Planes>() {
                planes.windows.borrow_mut().remove(&id);
            }
        });
        cx.set_global(Planes {
            windows: RefCell::new(HashMap::from([(
                Window::window_handle(window).window_id(),
                plane,
            )])),
            _closed: closed,
        });
    }
}

fn attach(window: &Window) -> Option<Plane> {
    let Some(RawWindowHandle::AppKit(handle)) = HasWindowHandle::window_handle(window)
        .ok()
        .map(|h| h.as_raw())
    else {
        return None;
    };
    // SAFETY: the open window owns the Metal view for the duration of this call.
    let metal: &NSView = unsafe { handle.ns_view.cast().as_ref() };
    // SAFETY: the Metal view is attached to the window's content view.
    let parent = unsafe { metal.superview() }?;
    let view = NSView::initWithFrame(NSView::alloc(metal.mtm()), parent.bounds());
    let canvas = NSView::initWithFrame(NSView::alloc(metal.mtm()), parent.bounds());
    canvas.setWantsLayer(true);
    view.addSubview(&canvas);
    parent.addSubview_positioned_relativeTo(&view, NSWindowOrderingMode::Below, Some(metal));
    Some(Plane {
        view,
        canvas,
        background: Default::default(),
    })
}

pub(crate) fn layout(bounds: Bounds<Pixels>, background: Hsla, window: &Window, cx: &App) {
    let Some(planes) = cx.try_global::<Planes>() else {
        return;
    };
    let mut windows = planes.windows.borrow_mut();
    let plane = match windows.entry(Window::window_handle(window).window_id()) {
        std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
        std::collections::hash_map::Entry::Vacant(entry) => {
            let Some(plane) = attach(window) else {
                return;
            };
            entry.insert(plane)
        }
    };
    let Some(window) = plane.view.window() else {
        return;
    };
    let Some(content) = window.contentView() else {
        return;
    };
    let room = content.bounds();
    if plane.view.frame() != room {
        plane.view.setFrame(room);
    }
    let rect = frame(bounds, room.size.height);
    if plane.canvas.frame() != rect {
        plane.canvas.setFrame(rect);
    }
    if plane.background.get() != Some(background)
        && let Some(layer) = plane.canvas.layer()
    {
        plane.background.set(Some(background));
        layer.setBackgroundColor(Some(&color(background).CGColor()));
    }
}

struct Capsule {
    sheet: Retained<NSGlassEffectView>,
    clip: Option<Retained<NSView>>,
    look: Option<(NSRect, bool, Option<Hsla>)>,
}
impl Drop for Capsule {
    fn drop(&mut self) {
        self.sheet.removeFromSuperview();
        if let Some(clip) = &self.clip {
            clip.removeFromSuperview();
        }
    }
}

pub(crate) fn draw(
    id: gpui::ElementId,
    bounds: Bounds<Pixels>,
    dark: bool,
    tint: Option<Hsla>,
    window: &mut Window,
    cx: &App,
) {
    let Some(planes) = cx.try_global::<Planes>() else {
        return;
    };
    let windows = planes.windows.borrow();
    let Some(plane) = windows.get(&Window::window_handle(window).window_id()) else {
        return;
    };
    let visible = bounds.intersect(&window.content_mask().bounds);
    if visible.is_empty() {
        return;
    }
    let height = plane.view.bounds().size.height;
    let rect = frame(bounds, height);
    window.with_global_id(id, |id, window| {
        window.with_element_state(id, |state: Option<Capsule>, _| {
            let mut capsule = state.unwrap_or_else(|| {
                let sheet = NSGlassEffectView::new(plane.view.mtm());
                sheet.setStyle(NSGlassEffectViewStyle::Regular);
                Capsule {
                    sheet,
                    clip: None,
                    look: None,
                }
            });
            let sheet = &capsule.sheet;
            // Scroll the original capsule through a clipping view. Resizing it to
            // the visible slice would move its centre and round the cut edge.
            let (parent, rect) = if visible == bounds {
                if let Some(clip) = capsule.clip.take() {
                    clip.removeFromSuperview();
                }
                (&*plane.view, rect)
            } else {
                let cut = frame(visible, height);
                let clip = capsule.clip.get_or_insert_with(|| {
                    let view = NSView::initWithFrame(NSView::alloc(plane.view.mtm()), cut);
                    view.setClipsToBounds(true);
                    view
                });
                if clip.frame() != cut {
                    clip.setFrame(cut);
                }
                // SAFETY: the retained views live throughout the parent check.
                if unsafe { clip.superview() }.as_deref() != Some(&*plane.view) {
                    plane.view.addSubview(clip);
                }
                let offset =
                    NSPoint::new(rect.origin.x - cut.origin.x, rect.origin.y - cut.origin.y);
                (&**clip, NSRect::new(offset, rect.size))
            };
            // SAFETY: querying a retained view's parent does not mutate the hierarchy.
            if unsafe { sheet.superview() }.as_deref() != Some(parent) {
                parent.addSubview(sheet);
            }
            if capsule.look != Some((rect, dark, tint)) {
                sheet.setFrame(rect);
                sheet.setCornerRadius(rect.size.height.min(rect.size.width) / 2.0);
                sheet.setTintColor(tint.map(color).as_deref());
                sheet.setAppearance(crate::web_page::appearance(dark).as_deref());
                capsule.look = Some((rect, dark, tint));
            }
            ((), capsule)
        })
    });
}

/// Unlike a header, a floating toolbar can cover already painted pixels, including
/// a web or video surface. GPUI composites this view at the toolbar's paint order.
#[derive(gpui::IntoElement)]
pub(crate) struct FloatingMaterial {
    pub id: gpui::ElementId,
    pub dark: bool,
    pub opacity: f32,
    pub fallback: Hsla,
}

impl gpui::RenderOnce for FloatingMaterial {
    fn render(self, window: &mut Window, cx: &mut App) -> impl gpui::IntoElement {
        use gpui::{ParentElement as _, Styled as _, div};
        use std::ptr::NonNull;

        let state = window.use_keyed_state(self.id, cx, |window, cx| {
            let sheet = NSGlassEffectView::new(objc2::MainThreadMarker::new()?);
            sheet.setStyle(NSGlassEffectViewStyle::Regular);
            // SAFETY: this newly allocated, unattached AppKit view is retained by
            // GPUI until the attachment is dropped. Only GPUI manages its frame.
            let view =
                unsafe { gpui::NativeView::new(NonNull::from(&*sheet).cast(), window, cx) }.ok()?;
            Some((sheet, view))
        });
        let layer = div().absolute().inset_0();
        let Some((sheet, view)) = state.read(cx) else {
            return layer.rounded(crate::theme::RADIUS_PILL).bg(self.fallback);
        };
        sheet.setAppearance(crate::web_page::appearance(self.dark).as_deref());
        sheet.setAlphaValue(self.opacity.into());
        let sheet = sheet.clone();
        layer
            .child(view.clone())
            .on_children_prepainted(move |children, _, _| {
                if let [bounds] = children.as_slice() {
                    let radius = f64::from(bounds.size.height.min(bounds.size.width)) / 2.;
                    if sheet.cornerRadius() != radius {
                        sheet.setCornerRadius(radius);
                    }
                }
            })
    }
}
