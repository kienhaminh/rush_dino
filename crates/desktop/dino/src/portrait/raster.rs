use super::{Appearance, Frame};

impl Appearance {
    /// Straight-alpha BGRA for GPUI, optionally padded by a silhouette band.
    pub fn render(self, frame: &Frame, pixels: u16, outline: Option<(u16, u32)>) -> Vec<u8> {
        let px = usize::from(pixels);
        if px == 0 {
            return Vec::new();
        }
        let gap = outline.map_or(0, |(w, _)| usize::from(w)).min((px - 1) / 2);
        let width = px - 2 * gap;
        // Oversample only the smallest chips to preserve teeth and highlights.
        let aa = if width <= 32 { 2 } else { 1 };
        let side = width * aa;
        let mut buffer = vec![0; side * side * 4];
        self.draw(frame, false, &mut buffer, side as u32);
        if aa == 1 && gap == 0 {
            for pixel in buffer.as_chunks_mut::<4>().0 {
                match *pixel {
                    [_, _, _, 0] => (),
                    [_, _, _, 255] => pixel.swap(0, 2),
                    [r, g, b, a] => {
                        let channel = |c| {
                            ((u16::from(c) * 255 + u16::from(a) / 2) / u16::from(a)).min(255) as u8
                        };
                        *pixel = [channel(b), channel(g), channel(r), a];
                    }
                }
            }
            return buffer;
        }
        let src = buffer.as_chunks::<4>().0;
        let mut data = vec![0; px * px * 4];
        let n = (aa * aa) as u32;
        for j in 0..width {
            for i in 0..width {
                let k = ((j + gap) * px + i + gap) * 4;
                // Normal roster sizes already have analytic edge coverage.
                if aa == 1 {
                    let [r, g, b, a] = src[j * side + i];
                    if a == 255 {
                        data[k..k + 4].copy_from_slice(&[b, g, r, 255]);
                        continue;
                    }
                    if a == 0 {
                        continue;
                    }
                }
                let mut sum = [0u32; 4];
                for y in 0..aa {
                    let k = (j * aa + y) * side + i * aa;
                    for sample in &src[k..k + aa] {
                        for (s, p) in sum.iter_mut().zip(sample) {
                            *s += u32::from(*p);
                        }
                    }
                }
                let [r, g, b, a] = sum;
                if a == 0 {
                    continue;
                }
                let channel = |c: u32| ((255 * c + a / 2) / a).min(255) as u8;
                data[k..k + 4].copy_from_slice(&[
                    channel(b),
                    channel(g),
                    channel(r),
                    ((a + n / 2) / n) as u8,
                ]);
            }
        }
        if let Some((_, surface)) = outline.filter(|_| gap != 0) {
            add_band(&mut data, px, gap, surface);
        }
        data
    }
}

// Dilate only the original silhouette, never the newly painted band.
fn add_band(data: &mut [u8], side: usize, gap: usize, surface: u32) {
    let [_, r, g, b] = surface.to_be_bytes();
    let alpha: Vec<_> = data.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
    for (k, p) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        if p[3] != 0 {
            continue;
        }
        let (x, y) = (k % side, k / side);
        let mut coverage = 0;
        for j in y.saturating_sub(gap)..=(y + gap).min(side - 1) {
            let dy = y.abs_diff(j);
            let dx = ((gap * gap - dy * dy) as f32).sqrt() as usize;
            let row = &alpha[j * side..(j + 1) * side];
            coverage = coverage.max(
                *row[x.saturating_sub(dx)..=(x + dx).min(side - 1)]
                    .iter()
                    .max()
                    .unwrap(),
            );
        }
        if coverage > 0 {
            p.copy_from_slice(&[b, g, r, coverage]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Species,
        portrait::{Motion, State::*},
    };

    #[test]
    fn every_activity_reads_at_chip_size_without_clipping() {
        for species in Species::ALL {
            let mut poses = std::collections::HashSet::new();
            let face = Appearance::new(species);
            for state in [
                Rest,
                Thinking,
                Reading,
                Writing,
                Focused,
                Waiting,
                Blocked,
                Hello,
                Done,
                Searching,
                Collaborating,
            ] {
                let pixels = face.render(&Frame::still(state), 68, None);
                let rgba = pixels.as_chunks::<4>().0;
                assert!(
                    rgba.iter().filter(|p| p[3] > 200).count() > 68 * 68 / 5,
                    "{species:?} {state:?} vanished"
                );
                assert!(
                    rgba.iter().enumerate().all(|(i, p)| {
                        // On a 68px chip the thought bubble can antialias
                        // into the top row. Its contour stays inside the cell.
                        p[3] < 128 || (1..67).contains(&(i % 68)) && (1..67).contains(&(i / 68))
                    }),
                    "{species:?} {state:?} touches the edge"
                );
                assert!(
                    poses.insert(pixels),
                    "{species:?} {state:?} duplicates another pose"
                );
            }
        }
    }

    #[test]
    fn rexs_two_upper_teeth_stay_inside_the_grin_through_a_rest_cycle() {
        let mut motion = Motion::default();
        for _ in 0..36 {
            let frame = motion.advance(Rest, 0.125, false);
            let pixels = Appearance::new(Species::Rex).render(&frame, 144, None);
            for range in [55..70, 74..89] {
                let tooth = (100..114).any(|y| {
                    range.clone().any(|x| {
                        let [b, g, r, a] = pixels.as_chunks::<4>().0[y * 144 + x];
                        a == 255 && r > 230 && g > 223 && b > 205
                    })
                });
                assert!(tooth, "missing tooth at {range:?}, {frame:?}");
            }
        }
    }
}
