//! Small SVG writer for the turnaround renderer. Coordinates are in sheet pixels.
use std::fmt::Write;

#[derive(Default)]
pub struct Art {
    seq: usize,
    data: String,
    pub(super) tint: Option<super::artwork::Tint>,
}
impl Art {
    pub fn new(tint: Option<super::artwork::Tint>) -> Self {
        Self {
            tint,
            data: String::with_capacity(16384),
            seq: 0,
        }
    }
    pub fn push(&mut self, xml: &str) {
        self.data.push_str(xml);
    }
    pub fn end(self) -> String {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="1080" height="1080" viewBox="-17 -17 348 348">{}</svg>"#,
            self.data
        )
    }
    fn paint(&mut self, kind: &str, coords: &str, stops: &str) -> String {
        self.seq += 1;
        let id = self.seq;
        let _ = write!(
            self.data,
            r#"<defs><{kind}Gradient id="p{id}" gradientUnits="userSpaceOnUse" {coords}>"#
        );
        for stop in stops.split_whitespace() {
            let mut bits = stop.split(':');
            let off = bits.next().unwrap();
            let rgb = bits.next().unwrap();
            let mapped;
            let rgb = if let Some(tint) = self.tint {
                let [_, r, g, b] = u32::from_str_radix(rgb, 16)
                    .expect("gradient color")
                    .to_be_bytes();
                let c = tint.apply(usvg::Color::new_rgb(r, g, b));
                mapped = format!("{:02x}{:02x}{:02x}", c.red, c.green, c.blue);
                &mapped
            } else {
                rgb
            };
            let alpha = bits.next().unwrap_or("1");
            let _ = write!(
                self.data,
                r##"<stop offset="{off}%" stop-color="#{rgb}" stop-opacity="{alpha}"/>"##
            );
        }
        let _ = write!(self.data, "</{kind}Gradient></defs>");
        format!("url(#p{id})")
    }
    pub fn linear(&mut self, y: f64, h: f64, stops: &str) -> String {
        self.paint(
            "linear",
            &format!(r#"x1="0" y1="{y:.3}" x2="0" y2="{:.3}""#, y + h),
            stops,
        )
    }
    pub fn radial(&mut self, x: f64, y: f64, r: f64, stops: &str) -> String {
        self.paint(
            "radial",
            &format!(r#"cx="{x:.3}" cy="{y:.3}" r="{r:.3}""#),
            stops,
        )
    }
    pub fn group(&mut self, transform: &str, opacity: f64) {
        let _ = write!(
            self.data,
            r#"<g transform="{transform}" opacity="{opacity:.4}">"#
        );
    }
    pub fn close(&mut self) {
        self.data.push_str("</g>");
    }
    pub fn clip(&mut self, d: &str) {
        self.seq += 1;
        let id = self.seq;
        let _ = write!(
            self.data,
            r#"<defs><clipPath id="m{id}"><path d="{d}"/></clipPath></defs><g clip-path="url(#m{id})">"#
        );
    }
    pub fn fill(&mut self, d: &str, paint: &str) {
        let _ = write!(self.data, r#"<path d="{d}" fill="{paint}"/>"#);
    }
    pub fn oval(
        &mut self,
        center: [f64; 2],
        radii: [f64; 2],
        angle: f64,
        paint: &str,
        opacity: f64,
    ) {
        let [x, y] = center;
        let [rx, ry] = radii;
        if opacity <= 0.0001 || rx <= 0.001 || ry <= 0.001 {
            return;
        }
        let _ = write!(
            self.data,
            r#"<ellipse cx="{x:.3}" cy="{y:.3}" rx="{rx:.3}" ry="{ry:.3}" fill="{paint}" opacity="{opacity:.4}" transform="rotate({angle:.3} {x:.3} {y:.3})"/>"#
        );
    }
}

pub fn curve(points: &[[f64; 2]]) -> String {
    debug_assert_eq!(points.len() % 3, 1);
    let mut d = format!("M{:.3} {:.3}C", points[0][0], points[0][1]);
    for [x, y] in &points[1..] {
        let _ = write!(d, "{x:.3} {y:.3} ");
    }
    d.push('Z');
    d
}

/// Shape-preserving cubic Hermite interpolation. A turning point has zero tangent.
pub fn sample(t: f64, keys: &[(f64, f64)]) -> f64 {
    let last = keys.len() - 1;
    if t <= keys[0].0 {
        return keys[0].1;
    }
    if t >= keys[last].0 {
        return keys[last].1;
    }
    let i = keys.partition_point(|(x, _)| *x <= t) - 1;
    let slope = |k: usize| (keys[k + 1].1 - keys[k].1) / (keys[k + 1].0 - keys[k].0);
    let tangent = |k: usize| {
        if k == 0 {
            return slope(0);
        }
        if k == last {
            return slope(last - 1);
        }
        let a = slope(k - 1);
        let b = slope(k);
        if a * b <= 0. {
            0.
        } else {
            2. * a * b / (a + b)
        }
    };
    let span = keys[i + 1].0 - keys[i].0;
    let u = (t - keys[i].0) / span;
    let v = 1. - u;
    keys[i].1 * v * v * (1. + 2. * u)
        + keys[i + 1].1 * u * u * (1. + 2. * v)
        + span * u * v * (tangent(i) * v - tangent(i + 1) * u)
}
pub fn ease(t: f64, a: f64, b: f64) -> f64 {
    let k = ((t - a) / (b - a)).clamp(0., 1.);
    k * k * (3. - 2. * k)
}
pub fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}
