//! A face painted by code: nobody's likeness, so tests and screenshots need no footage.

/// Where the face is and what it does, in shares of the picture.
#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub x: f32,
    pub y: f32,
    /// The height of the head.
    pub height: f32,
    /// How far the lips are apart, from 0 to 1.
    pub mouth: f32,
    /// The color of the skin in full light, from 0 to 1.
    pub skin: [f32; 3],
}

impl Default for Pose {
    fn default() -> Self {
        Self {
            x: 0.5,
            y: 0.44,
            height: 0.5,
            mouth: 0.0,
            skin: [0.86, 0.66, 0.55],
        }
    }
}

type Rgb = [f32; 3];

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn scale(a: Rgb, k: f32) -> Rgb {
    a.map(|v| v * k)
}

/// 1 inside, 0 outside, with a soft edge around `edge`.
fn inside(distance: f32, soft: f32) -> f32 {
    (0.5 - distance / soft).clamp(0.0, 1.0)
}

fn ellipse(x: f32, y: f32, rx: f32, ry: f32) -> f32 {
    ((x / rx).powi(2) + (y / ry).powi(2)).sqrt() - 1.0
}

fn blob(x: f32, y: f32, rx: f32, ry: f32) -> f32 {
    (-(x / rx).powi(2) - (y / ry).powi(2)).exp()
}

/// The same noise every run.
fn hash(x: i32, y: i32) -> f32 {
    let mut n = (x.wrapping_mul(374_761_393) as u32) ^ (y.wrapping_mul(668_265_263) as u32);
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0xffff) as f32 / 65_535.0 - 0.5
}

fn patches(x: f32, y: f32) -> f32 {
    let (cx, cy) = (x.floor(), y.floor());
    let (fx, fy) = (x - cx, y - cy);
    let (fx, fy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let at = |dx: i32, dy: i32| hash(cx as i32 + dx, cy as i32 + dy);
    let top = at(0, 0) + (at(1, 0) - at(0, 0)) * fx;
    let bottom = at(0, 1) + (at(1, 1) - at(0, 1)) * fx;
    top + (bottom - top) * fy
}

/// Spots on the skin, in head units.
pub const SPOTS: [(f32, f32, f32); 5] = [
    (-0.19, 0.13, 0.011),
    (0.2, 0.16, 0.013),
    (0.05, -0.27, 0.012),
    (-0.12, -0.25, 0.009),
    (0.13, 0.29, 0.011),
];

/// RGB pixels of a person in front of a plain wall.
pub fn paint(width: usize, height: usize, pose: Pose) -> Vec<u8> {
    let unit = pose.height * height as f32;
    let (left, top) = (pose.x * width as f32, pose.y * height as f32);
    let mut pixels = Vec::with_capacity(width * height * 3);
    for row in 0..height {
        for column in 0..width {
            let x = (column as f32 + 0.5 - left) / unit;
            let y = (row as f32 + 0.5 - top) / unit;
            let color = point(x, y, &pose, 3.0 / unit);
            let grain = hash(column as i32, row as i32) * 0.012;
            for value in color {
                pixels.push(((value + grain).clamp(0.0, 1.0) * 255.0).round() as u8);
            }
        }
    }
    pixels
}

/// How wide the head is on each side at `y`: round on top, a jaw below.
fn half_width(y: f32) -> f32 {
    if y < 0.0 {
        0.36 * (1.0 - (y / 0.52).powi(2)).max(0.0).sqrt()
    } else {
        let t = (y / 0.5).min(1.0);
        0.36 * (1.0 - t.powf(2.6)).max(0.0).powf(0.62)
    }
}

fn point(x: f32, y: f32, pose: &Pose, soft: f32) -> Rgb {
    let wall = mix(
        [0.62, 0.68, 0.72],
        [0.42, 0.48, 0.55],
        y * 0.6 + 0.4 + x * 0.2,
    );
    let hair = mix(
        [0.13, 0.09, 0.07],
        [0.24, 0.17, 0.12],
        0.5 + patches(x * 90.0, y * 6.0),
    );
    let skin = pose.skin;
    let mut color = wall;

    // Hair behind the head, neck and shirt.
    color = mix(
        color,
        hair,
        inside(ellipse(x, y + 0.1, 0.44, 0.5), soft * 3.0),
    );
    let neck = inside(x.abs() - 0.17 - (y - 0.4).max(0.0) * 0.12, soft) * inside(0.2 - y, soft);
    let shade = 0.62 + 0.25 * ((y - 0.42) / 0.2).clamp(0.0, 1.0) - x.abs() * 0.8;
    color = mix(color, scale(skin, shade), neck);
    let shirt = 0.66 + (x.abs() - 0.1).max(0.0).powf(1.5) * 0.35 - (0.02 - x.abs()).max(0.0);
    color = mix(color, [0.18, 0.28, 0.42], inside(shirt - y, soft * 2.0));

    // Ears.
    let ear = inside(ellipse(x.abs() - 0.365, y - 0.02, 0.045, 0.1), 0.15);
    color = mix(color, scale(skin, 0.72), ear);

    let side = half_width(y);
    let head = if y.abs() < 0.52 {
        inside(x.abs() - side, soft)
    } else {
        0.0
    };
    if head > 0.0 {
        color = mix(color, face(x, y, pose.mouth, soft, skin, side), head);
        // The hairline.
        let line = -0.33 + 0.5 * x * x + 0.012 * patches(x * 40.0, 1.0);
        color = mix(color, hair, inside(y - line, 0.03) * head);
    }
    color
}

fn face(x: f32, y: f32, mouth: f32, soft: f32, skin: Rgb, side: f32) -> Rgb {
    // Light from the upper left on a round head.
    let nx = (x / side.max(0.05)).clamp(-1.0, 1.0);
    let ny = (y / 0.52).clamp(-1.0, 1.0);
    let nz = (1.0 - nx * nx * 0.85 - ny * ny * 0.45).max(0.02).sqrt();
    let light = (0.36 + 0.68 * (nz * 0.86 - nx * 0.22 - ny * 0.24)).clamp(0.2, 1.1);
    let mut light = light + patches(x * 26.0, y * 26.0) * 0.05;

    let a = x.abs();
    // Eye sockets, nose, folds beside the mouth, under the lip.
    light -= 0.17 * blob(a - 0.155, y + 0.075, 0.09, 0.045);
    light -= 0.12 * blob(a - 0.15, y - 0.035, 0.075, 0.028);
    light -= 0.12 * blob(a - 0.055, y + 0.02, 0.022, 0.09);
    light += 0.09 * blob(x, y - 0.03, 0.022, 0.12);
    light += 0.08 * blob(x, y - 0.12, 0.035, 0.03);
    light -= 0.2 * blob(x, y - 0.185, 0.07, 0.016);
    light -= 0.13 * blob(a - 0.075, y - 0.135, 0.012, 0.03);
    let fold = a - (0.085 + (y - 0.14) * 0.42);
    light -= 0.1 * (-(fold / 0.012).powi(2)).exp() * blob(0.0, y - 0.21, 1.0, 0.07);
    light -= 0.13 * blob(x, y - 0.335, 0.07, 0.016);
    light += 0.05 * blob(a - 0.2, y - 0.09, 0.08, 0.06);
    let mut color = scale(skin, light);
    let flush = 0.35 * blob(a - 0.2, y - 0.12, 0.1, 0.08) + patches(x * 14.0, y * 14.0) * 0.12;
    let red = [skin[0] * 1.08, skin[1] * 0.76, skin[2] * 0.82];
    color = mix(color, scale(red, light), flush);
    for (sx, sy, r) in SPOTS {
        let spot = [skin[0] * 0.58, skin[1] * 0.38, skin[2] * 0.36];
        color = mix(color, spot, 0.75 * blob(x - sx, y - sy, r, r));
    }

    // Nostrils.
    let nostril = blob(a - 0.036, y - 0.158, 0.016, 0.009);
    color = mix(color, [0.2, 0.09, 0.07], nostril * 0.95);

    // Brows.
    let arch = -0.165 - 0.035 * (1.0 - ((a - 0.165) / 0.09).powi(2)).max(-1.0);
    let thick = 0.017 * (1.0 - ((a - 0.16) / 0.105).powi(4)).max(0.0);
    let brow = inside((y - arch).abs() - thick, 0.012);
    color = mix(
        color,
        [0.2, 0.13, 0.1],
        if thick > 0.0 { brow * 0.9 } else { 0.0 },
    );

    // Eyes: the lids are two curves that meet at the corners.
    let ex = a - 0.155;
    let open = 1.0 - (ex / 0.072).powi(2);
    if open > -0.3 {
        let upper = -0.055 - 0.034 * open.max(0.0).powf(0.8);
        let lower = -0.055 + 0.02 * open.max(0.0).powf(0.8);
        let eye = if open > 0.0 {
            inside(upper - y, soft) * inside(y - lower, soft)
        } else {
            0.0
        };
        let mut ball = scale([0.93, 0.9, 0.88], 0.9 - 0.8 * (ex / 0.1).powi(2));
        let iris = (ex * ex + (y + 0.068).powi(2)).sqrt();
        ball = mix(ball, [0.3, 0.19, 0.11], inside(iris - 0.03, soft));
        ball = mix(ball, [0.03, 0.02, 0.02], inside(iris - 0.013, soft));
        let glint = ((x - x.signum() * 0.155 + 0.01).powi(2) + (y + 0.079).powi(2)).sqrt();
        ball = mix(ball, [1.0, 1.0, 1.0], inside(glint - 0.0055, soft));
        color = mix(color, ball, eye);
        let lash = inside((y - upper).abs() - 0.006, soft) * inside(-open, 0.2);
        color = mix(color, [0.1, 0.06, 0.05], lash);
        let crease = inside((y - upper + 0.018).abs() - 0.002, 0.006) * inside(0.1 - open, 0.2);
        color = mix(color, scale(color, 0.72), crease);
        let lid = inside((y - lower - 0.002).abs() - 0.002, 0.006) * inside(0.05 - open, 0.2);
        color = mix(color, scale(color, 0.75), lid * 0.7);
    }

    // Mouth.
    let mx = x / 0.115;
    if mx.abs() < 1.0 {
        let arch = 1.0 - mx * mx;
        let bow = 0.012 * (-(x / 0.018).powi(2)).exp();
        let gap = 0.055 * mouth * arch.powf(0.7);
        let line = 0.252 - 0.012 * mx * mx;
        let upper = line - gap * 0.35;
        let lower = line + gap * 0.65;
        let top = upper - 0.026 * arch.powf(0.6) + bow;
        let bottom = lower + 0.036 * arch.powf(0.6);
        let lips = inside(top - y, soft) * inside(y - bottom, soft);
        let tone = if y < line { 0.78 } else { 0.95 };
        color = mix(color, scale([0.76, 0.38, 0.36], tone), lips);
        let open = inside(upper - y, soft) * inside(y - lower, soft);
        if gap > 0.004 {
            let teeth = inside(y - upper - gap * 0.55, soft * 2.0) * inside(mx.abs() - 0.75, 0.2);
            let within = mix([0.22, 0.07, 0.07], [0.84, 0.78, 0.62], teeth);
            color = mix(color, within, open);
        } else {
            let seam = inside((y - line).abs() - 0.004, soft);
            color = mix(color, [0.35, 0.14, 0.13], seam);
        }
    }
    color
}
