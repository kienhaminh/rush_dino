//! Soft light in portrait coordinates. The features carry their gradients
//! when the head turns, and a clipped paint pass leaves the edge antialiased.
use crate::render::{Canvas, oval};

#[derive(Clone, Copy)]
pub(crate) struct Color([f32; 3]);

pub(crate) const fn rgb(color: u32) -> Color {
    let [_, r, g, b] = color.to_be_bytes();
    Color([r as f32, g as f32, b as f32])
}

impl Color {
    #[inline]
    pub fn to_bytes(self) -> [u8; 3] {
        self.0.map(|c| (c + 0.5) as u8)
    }
    #[inline]
    pub fn tint(self, color: u32, strength: f32) -> Self {
        let a = strength.clamp(0., 1.);
        let b = rgb(color);
        Self(std::array::from_fn(|i| {
            self.0[i] + (b.0[i] - self.0[i]) * a
        }))
    }
}

// A feathered spot, also used for reflected light at the edge of a form.
#[inline]
pub(crate) fn glow(x: f32, y: f32) -> f32 {
    let k = (1. - x * x - y * y).max(0.);
    k * k * k
}

impl Canvas {
    pub fn pearl(&mut self, base: u32, x: f32, y: f32, rx: f32, ry: f32) {
        self.shade(&oval(x, y, rx, ry), |u, v| {
            let dx = (u - x) / rx;
            let dy = (v - y) / ry;
            let r = dx * dx + dy * dy;
            let highlight = glow((dx - 0.36) * 1.6, (dy + 0.64) * 2.);
            let rim = ((r - 0.72) * 3.6).max(0.) * (0.6 - dy * 0.4);
            rgb(base)
                .tint(0x191347, 0.16 + 0.29 * dy + 0.23 * r)
                .tint(0xdbe7ff, 0.43 * highlight + 0.37 * rim)
        });
    }
}
