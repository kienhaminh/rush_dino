//! Group redraws by view. When a window displays a dense grid of small
//! animated portraits, stagger raster work instead of blocking interaction.
use std::collections::{HashMap, HashSet};

use gpui::{App, EntityId, Global, Window, WindowId};

#[derive(Default)]
struct Windows(HashMap<WindowId, Batch>);
impl Global for Windows {}

#[derive(Default)]
struct Batch {
    views: HashSet<EntityId>,
    slots: HashMap<EntityId, usize>,
    portraits: HashMap<EntityId, usize>,
    cost: usize,
    stride: usize,
    frame: usize,
}

// A raster has both per-pixel shading and fixed vector setup costs. Leave
// headroom for text, input and compositing after about 16 Retina peers.
const FRAME_BUDGET: usize = 16 * (112 * 112 + 2400);

impl Batch {
    fn begin_frame(&mut self) {
        self.stride = self.cost.div_ceil(FRAME_BUDGET).clamp(1, 8);
        self.frame = (self.frame + 1) % self.stride;
        self.cost = 0;
        std::mem::swap(&mut self.slots, &mut self.portraits);
        self.portraits.clear();
    }

    fn register(&mut self, id: EntityId, side: usize) {
        let slot = self.portraits.len();
        self.portraits.entry(id).or_insert_with(|| {
            self.cost += side * side + 2400;
            slot
        });
    }

    fn due(&self, id: EntityId) -> bool {
        self.stride <= 1
            || self
                .slots
                .get(&id)
                .is_none_or(|slot| slot % self.stride == self.frame)
    }
}

/// Only portraits that requested another frame count towards the budget.
/// New or returning rows draw immediately, even when the last frame was busy.
pub(super) fn due(window: &Window, cx: &App, id: EntityId) -> bool {
    cx.try_global::<Windows>()
        .and_then(|w| w.0.get(&window.window_handle().window_id()))
        .is_none_or(|batch| batch.due(id))
}

pub(super) fn request(window: &Window, cx: &mut App, portrait: EntityId, size: f32) {
    if !cx.has_global::<Windows>() {
        cx.set_global(Windows::default());
        cx.on_window_closed(|cx, id| {
            cx.global_mut::<Windows>().0.remove(&id);
        })
        .detach();
    }
    let id = window.window_handle().window_id();
    let batch = cx.global_mut::<Windows>().0.entry(id).or_default();
    if size <= 64. {
        batch.register(portrait, (size * window.scale_factor()).round() as usize);
    }
    let first = batch.views.is_empty();
    batch.views.insert(window.current_view());
    if first {
        window.on_next_frame(move |_, cx| {
            let Some(batch) = cx.global_mut::<Windows>().0.get_mut(&id) else {
                return;
            };
            batch.begin_frame();
            let views = std::mem::take(&mut batch.views);
            for view in views {
                cx.notify(view);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_windows_rotate_through_every_portrait_and_release_hidden_rows() {
        let mut batch = Batch::default();
        let register = |batch: &mut Batch, count: u64| {
            for n in 1..=count {
                batch.register(n.into(), 112);
                batch.register(n.into(), 112);
            }
            batch.begin_frame();
        };
        register(&mut batch, 100);
        let stride = batch.stride;
        assert!(stride > 1);
        let mut updates = [0; 100];
        for _ in 0..stride {
            assert!(batch.due(101.into()));
            for (i, times) in updates.iter_mut().enumerate() {
                *times += usize::from(batch.due((i as u64 + 1).into()));
            }
            register(&mut batch, 100);
        }
        assert_eq!(updates, [1; 100]);
        register(&mut batch, 16);
        assert_eq!(batch.slots.len(), 16);
        assert_eq!(batch.stride, 1);
        assert!((1..=16).all(|i| batch.due(i.into())));
    }
}
