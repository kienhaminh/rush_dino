//! Parse each embedded portrait once. At draw time the only changes to the
//! geometry are transforms for the named groups, including their local clips.
use super::{Appearance, Species, Transforms};
use crate::Marking;
use std::sync::{Arc, Mutex, OnceLock};
use tiny_skia::{
    Color, FillRule, GradientStop, Mask, Paint, Path, PixmapMut, Shader, SpreadMode, Transform,
};

pub(super) const SOURCES: [&str; Species::ALL.len()] = {
    macro_rules! head {
        ($name:literal) => {
            include_str!(concat!(
                "../../../../../assets/mascot/vector/",
                $name,
                ".svg"
            ))
        };
    }
    [
        head!("rex"),
        head!("stegosaurus"),
        head!("ankylosaurus"),
        head!("brachiosaurus"),
        head!("triceratops"),
        head!("carnotaurus"),
        head!("velociraptor"),
        head!("parasaurolophus"),
        head!("spinosaurus"),
        head!("dilophosaurus"),
        head!("pachycephalosaurus"),
        head!("styracosaurus"),
        head!("oviraptor"),
        head!("amargasaurus"),
        head!("therizinosaurus"),
        head!("corythosaurus"),
    ]
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Joint {
    Root,
    Crest,
    Eye(usize),
    Gaze(usize),
    Brow(usize),
    Jaw,
    Smile,
}

impl Joint {
    fn named(id: &str) -> Self {
        match id.rsplit('-').next().unwrap_or_default() {
            "crest" => Self::Crest,
            "eyeL" => Self::Eye(0),
            "eyeR" => Self::Eye(1),
            "lookL" => Self::Gaze(0),
            "lookR" => Self::Gaze(1),
            "browL" => Self::Brow(0),
            "browR" => Self::Brow(1),
            "jaw" => Self::Jaw,
            "smile" => Self::Smile,
            _ => Self::Root,
        }
    }

    fn local(self, pose: &Transforms) -> Transform {
        match self {
            Self::Root => Transform::identity(),
            Self::Crest => pose.crest,
            Self::Eye(i) => pose.eyes[i],
            Self::Gaze(i) => pose.gaze[i],
            Self::Brow(i) => pose.brows[i],
            Self::Jaw => pose.jaw,
            Self::Smile => pose.smile,
        }
    }
}

struct Layer {
    joint: Joint,
    transform: Transform,
    clip: Option<Path>,
    items: Vec<Item>,
}

enum Item {
    Layer(Layer),
    Fill(Path, Paint<'static>),
}

// Base colours in character.json, in stored species order. Shift only skin
// pigments. Keep the original contrast, shell highlights and ivory horns.
pub(super) const BASE: [u32; 16] = [
    0x6274f3, 0xffbd35, 0xff8e7e, 0x48cfcf, 0x5ad5ac, 0xed444f, 0xf75b99, 0xbd88e6, 0x258ccc,
    0xff912f, 0xb47049, 0x9c56ae, 0xffd6aa, 0x8fa7ca, 0xb8d535, 0x635d96,
];

#[derive(Clone, Copy)]
pub(super) struct Tint {
    pub(super) source: u32,
    pub(super) target: u32,
}

impl Tint {
    pub(super) fn apply(self, c: usvg::Color) -> usvg::Color {
        let tone =
            |r: u8, g: u8, b: u8| (f32::from(r.max(g).max(b)) + f32::from(r.min(g).min(b))) * 0.5;
        let [_, r, g, b] = self.source.to_be_bytes();
        let level = tone(r, g, b);
        let value = tone(c.red, c.green, c.blue);
        let chroma = |r: u8, g: u8, b: u8| {
            (f32::from(g) - f32::from(b))
                .atan2((2. * f32::from(r) - f32::from(g) - f32::from(b)) * 0.57735)
        };
        // Contrasting accents retain their original hues.
        if (chroma(r, g, b) - chroma(c.red, c.green, c.blue)).cos() < 0.78 {
            return c;
        }
        let shade = |v: u8| {
            let v = f32::from(v);
            let mapped = if value < level {
                v * value / level
            } else {
                v + (255. - v) * (value - level) / (255. - level)
            };
            mapped.round() as u8
        };
        let [_, r, g, b] = self.target.to_be_bytes();
        usvg::Color::new_rgb(shade(r), shade(g), shade(b))
    }
}

fn paint_for(fill: &usvg::Fill, tint: Option<Tint>) -> Paint<'static> {
    // These warm ivory horns overlap their species' skin hue.
    let id = match fill.paint() {
        usvg::Paint::LinearGradient(g) => g.id(),
        usvg::Paint::RadialGradient(g) => g.id(),
        _ => "",
    };
    let tint = tint.filter(|_| {
        !matches!(
            id,
            "ankylosaurus-6" | "ankylosaurus-7" | "carnotaurus-5" | "carnotaurus-6"
        )
    });
    let color = |c: usvg::Color, opacity: usvg::Opacity| {
        let c = tint.map_or(c, |t| t.apply(c));
        Color::from_rgba8(c.red, c.green, c.blue, (fill.opacity() * opacity).to_u8())
    };
    let stops = |g: &usvg::BaseGradient| {
        g.stops()
            .iter()
            .map(|s| GradientStop::new(s.offset().get(), color(s.color(), s.opacity())))
            .collect()
    };
    let shader = match fill.paint() {
        usvg::Paint::Color(c) => Shader::SolidColor(color(*c, usvg::Opacity::ONE)),
        usvg::Paint::LinearGradient(g) => tiny_skia::LinearGradient::new(
            (g.x1(), g.y1()).into(),
            (g.x2(), g.y2()).into(),
            stops(g),
            SpreadMode::Pad,
            g.transform(),
        )
        .expect("valid portrait linear gradient"),
        usvg::Paint::RadialGradient(g) => tiny_skia::RadialGradient::new(
            (g.fx(), g.fy()).into(),
            (g.cx(), g.cy()).into(),
            g.r().get(),
            stops(g),
            SpreadMode::Pad,
            g.transform(),
        )
        .expect("valid portrait radial gradient"),
        usvg::Paint::Pattern(_) => unreachable!("portraits use gradients and solid fills"),
    };
    Paint {
        shader,
        ..Paint::default()
    }
}

impl Layer {
    fn load(group: &usvg::Group, tint: Option<Tint>) -> Self {
        let tint = match Joint::named(group.id()) {
            Joint::Eye(_) | Joint::Gaze(_) | Joint::Smile | Joint::Brow(_) => None,
            _ if group.id().ends_with("-front")
                || matches!(
                    group.id(),
                    "stegosaurus-bill"
                        | "oviraptor-bill"
                        | "therizinosaurus-bill"
                        | "oviraptor-top"
                ) =>
            {
                None
            }
            _ => tint,
        };
        let clip = group.clip_path().map(|clip| {
            let [usvg::Node::Path(path)] = clip.root().children() else {
                panic!("each portrait mask must be a single contour")
            };
            path.data()
                .clone()
                .transform(clip.transform())
                .expect("valid clip")
        });
        let items = group
            .children()
            .iter()
            .map(|child| match child {
                usvg::Node::Group(child) => Item::Layer(Self::load(child, tint)),
                usvg::Node::Path(path) => Item::Fill(
                    path.data().clone(),
                    paint_for(path.fill().expect("filled portrait contours"), tint),
                ),
                _ => unreachable!("the portrait bundle is entirely vector"),
            })
            .collect();
        Self {
            joint: Joint::named(group.id()),
            transform: group.transform(),
            clip,
            items,
        }
    }

    fn draw(
        &self,
        canvas: &mut PixmapMut<'_>,
        parent: Transform,
        pose: &Transforms,
        mask: &mut Mask,
        clipped: bool,
    ) {
        let local = self.joint.local(pose);
        if local.sy == 0. {
            return;
        }
        let transform = parent.pre_concat(local).pre_concat(self.transform);
        if let Some(path) = &self.clip {
            debug_assert!(!clipped, "each rig layer uses a single mask");
            mask.clear();
            mask.fill_path(path, FillRule::Winding, true, transform);
        }
        let clipped = clipped || self.clip.is_some();
        for item in &self.items {
            match item {
                Item::Layer(child) => child.draw(canvas, transform, pose, mask, clipped),
                Item::Fill(path, paint) => canvas.fill_path(
                    path,
                    paint,
                    FillRule::Winding,
                    transform,
                    clipped.then_some(&*mask),
                ),
            }
        }
    }
}

fn load(species: Species, skin: Option<u32>) -> Layer {
    static TREES: [OnceLock<usvg::Tree>; Species::ALL.len()] =
        [const { OnceLock::new() }; Species::ALL.len()];
    let index = species as usize;
    let svg = TREES[index].get_or_init(|| {
        usvg::Tree::from_str(SOURCES[index], &usvg::Options::default())
            .expect("valid embedded portrait")
    });
    Layer::load(
        svg.root(),
        skin.map(|target| Tint {
            source: BASE[index],
            target,
        }),
    )
}

pub(super) fn paint(
    appearance: Appearance,
    pose: &Transforms,
    base: Transform,
    canvas: &mut PixmapMut<'_>,
) {
    let species = appearance.species;
    let index = species as usize;
    let head = base.pre_concat(pose.head);
    let mut draw = |layer: &Layer| {
        let mut mask = Mask::new(canvas.width(), canvas.height()).expect("nonempty canvas");
        layer.draw(canvas, head, pose, &mut mask, false);
    };
    if let Some(skin) = appearance.skin {
        // One custom material per species is enough for the live inspector.
        // Roster entries cache their finished pixels at the UI layer.
        type Material = Mutex<Option<(u32, Arc<Layer>)>>;
        static CUSTOM: [Material; Species::ALL.len()] =
            [const { Mutex::new(None) }; Species::ALL.len()];
        let layer = {
            let mut cached = CUSTOM[index].lock().unwrap();
            if cached.as_ref().is_none_or(|(c, _)| *c != skin) {
                *cached = Some((skin, Arc::new(load(species, Some(skin)))));
            }
            cached.as_ref().unwrap().1.clone()
        };
        draw(&layer);
    } else {
        static ORIGINALS: [OnceLock<Layer>; Species::ALL.len()] =
            [const { OnceLock::new() }; Species::ALL.len()];
        draw(ORIGINALS[index].get_or_init(|| load(species, None)));
    }
    if appearance.marking != Marking::Natural && canvas.width() >= 72 {
        freckles(canvas, head, species, appearance.marking);
    }
}

fn freckles(canvas: &mut PixmapMut<'_>, head: Transform, species: Species, marking: Marking) {
    use tiny_skia::{PathBuilder, Rect};
    let [l, r, radius, y, ..] = super::acting::anchors(species);
    let mut paint = Paint::default();
    paint.set_color_rgba8(71, 34, 75, 78);
    for (x, sign) in [(l, -1.), (r, 1.)] {
        let at = head.pre_translate(x + sign * radius * 0.76, y + radius + 5.);
        let mut dot = |dx: f32, dy: f32, rx: f32, ry: f32, angle: f32| {
            let path = PathBuilder::from_oval(Rect::from_xywh(-rx, -ry, rx * 2., ry * 2.).unwrap())
                .unwrap();
            canvas.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                at.pre_translate(sign * dx, dy).pre_rotate(sign * angle),
                None,
            );
        };
        match marking {
            Marking::Natural => (),
            Marking::Spots => {
                dot(-5., 1., 2., 2., 0.);
                dot(1., -2., 2.4, 2.4, 0.);
                dot(5., 3., 1.7, 1.7, 0.);
            }
            Marking::Stripes => {
                dot(-3., 0., 1.8, 4.5, 24.);
                dot(3., -1., 1.7, 3.8, 24.);
            }
            Marking::Petals => {
                dot(-3., 0., 1.9, 4., -35.);
                dot(3., 0., 1.9, 4., 35.);
            }
        }
    }
}
