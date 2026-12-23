//! Small pictures of numbers, and the filters the skin tools are made of.
use crate::face::Point;

#[derive(Clone, Debug)]
pub(crate) struct Plane {
    pub width: usize,
    pub height: usize,
    pub data: Vec<f32>,
}

impl Plane {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            data: vec![0.0; width * height],
        }
    }

    pub fn map(&self, each: impl Fn(f32) -> f32) -> Self {
        Self {
            data: self.data.iter().map(|value| each(*value)).collect(),
            ..*self
        }
    }

    pub fn with(&self, other: &Self, each: impl Fn(f32, f32) -> f32) -> Self {
        Self {
            data: self
                .data
                .iter()
                .zip(&other.data)
                .map(|(a, b)| each(*a, *b))
                .collect(),
            ..*self
        }
    }

    pub fn at(&self, x: isize, y: isize) -> f32 {
        let x = x.clamp(0, self.width as isize - 1) as usize;
        let y = y.clamp(0, self.height as isize - 1) as usize;
        self.data[y * self.width + x]
    }

    /// The mean of the square around each pixel. For values from 0 up: what the running sums
    /// lose to rounding never takes a mask below 0.
    pub fn blur(&self, radius: f32) -> Self {
        let radius = radius.round().max(0.0) as usize;
        if radius == 0 {
            return self.clone();
        }
        let (width, height) = (self.width, self.height);
        let mut rows = Self::new(width, height);
        for (from, to) in self
            .data
            .chunks_exact(width)
            .zip(rows.data.chunks_exact_mut(width))
        {
            let mut sum: f32 = from[..radius.min(width)].iter().sum();
            let mut count = radius.min(width);
            for x in 0..width {
                if x + radius < width {
                    sum += from[x + radius];
                    count += 1;
                }
                if x > radius {
                    sum -= from[x - radius - 1];
                    count -= 1;
                }
                to[x] = (sum / count as f32).max(0.0);
            }
        }
        let mut result = Self::new(width, height);
        let mut sums = vec![0.0f32; width];
        let mut count = radius.min(height);
        for row in rows.data.chunks_exact(width).take(count) {
            for (sum, value) in sums.iter_mut().zip(row) {
                *sum += value;
            }
        }
        for y in 0..height {
            if y + radius < height {
                count += 1;
                let row = &rows.data[(y + radius) * width..][..width];
                for (sum, value) in sums.iter_mut().zip(row) {
                    *sum += value;
                }
            }
            if y > radius {
                count -= 1;
                let row = &rows.data[(y - radius - 1) * width..][..width];
                for (sum, value) in sums.iter_mut().zip(row) {
                    *sum -= value;
                }
            }
            let share = 1.0 / count as f32;
            for (to, sum) in result.data[y * width..][..width].iter_mut().zip(&sums) {
                *to = (sum * share).max(0.0);
            }
        }
        result
    }

    /// Two blurs, for a round falloff.
    pub fn soften(&self, radius: f32) -> Self {
        self.blur(radius).blur(radius)
    }

    /// The mean around each pixel of what `mask` covers. Where it covers nothing near, the
    /// pixel itself.
    pub fn blur_in(&self, mask: &Self, radius: f32) -> Self {
        let sums = self.with(mask, |value, mask| value * mask).soften(radius);
        let covered = mask.soften(radius);
        let mut result = self.clone();
        for ((value, sum), covered) in result.data.iter_mut().zip(&sums.data).zip(&covered.data) {
            if *covered > 0.004 {
                *value = sum / covered;
            }
        }
        result
    }

    /// Flattens what varies by less than `contrast` and keeps the edges: He, Sun and Tang's
    /// guided filter, with the picture as its own guide.
    pub fn flatten(&self, radius: f32, contrast: f32) -> Self {
        let mean = self.blur(radius);
        let square = self.map(|value| value * value).blur(radius);
        let slope = mean.with(&square, |mean, square| {
            let varies = (square - mean * mean).max(0.0);
            varies / (varies + contrast * contrast)
        });
        let offset = mean.with(&slope, |mean, slope| mean * (1.0 - slope));
        let (slope, offset) = (slope.blur(radius), offset.blur(radius));
        let mut result = self.clone();
        for ((value, slope), offset) in result.data.iter_mut().zip(&slope.data).zip(&offset.data) {
            *value = *value * slope + offset;
        }
        result
    }

    /// Sets the pixels inside the polygon to `value`.
    pub fn fill(&mut self, polygon: &[Point], value: f32) {
        let mut crossings = Vec::new();
        for y in 0..self.height {
            let line = y as f32 + 0.5;
            crossings.clear();
            for (i, a) in polygon.iter().enumerate() {
                let b = polygon[(i + 1) % polygon.len()];
                if (a[1] <= line) != (b[1] <= line) {
                    crossings.push(a[0] + (line - a[1]) / (b[1] - a[1]) * (b[0] - a[0]));
                }
            }
            crossings.sort_by(f32::total_cmp);
            for &[from, to] in crossings.as_chunks::<2>().0 {
                let edge = |x: f32| (x - 0.5).ceil().clamp(0.0, self.width as f32) as usize;
                let (from, to) = (edge(from), edge(to));
                self.data[y * self.width + from..y * self.width + to].fill(value);
            }
        }
    }

    /// One row of a picture that has `1 / step` pixels for each of these.
    pub fn row(&self, y: usize, step: f32, row: &mut [f32]) {
        let place = |at: usize, side: usize| {
            let at = ((at as f32 + 0.5) * step - 0.5).clamp(0.0, side as f32 - 1.0);
            let low = at as usize;
            (low, (low + 1).min(side - 1), at - low as f32)
        };
        let (top, bottom, down) = place(y, self.height);
        let top = &self.data[top * self.width..][..self.width];
        let bottom = &self.data[bottom * self.width..][..self.width];
        for (x, value) in row.iter_mut().enumerate() {
            let (left, right, along) = place(x, self.width);
            let upper = top[left] + (top[right] - top[left]) * along;
            let lower = bottom[left] + (bottom[right] - bottom[left]) * along;
            *value = upper + (lower - upper) * down;
        }
    }
}
