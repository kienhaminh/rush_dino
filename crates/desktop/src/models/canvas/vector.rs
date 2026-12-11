//! Converts the supported subset of SVG into reusable, root-coordinate paths.
use kurbo::{BezPath, Point, Shape};
use std::sync::{Arc, OnceLock};
use usvg::tiny_skia_path::{Path, PathSegment, Transform};

const MAX_SOURCE: usize = 1024 * 1024;
const MAX_SEGMENTS: usize = 100_000;
const MAX_NODES: usize = 20_000;
const MAX_SHAPES: usize = 30_000;

#[derive(Clone, Debug)]
pub struct VectorScene {
    pub size: [f32; 2],
    pub shapes: Vec<VectorShape>,
    segments: usize,
}

#[derive(Clone, Debug)]
pub struct VectorShape {
    pub path: Path,
    pub rgba: u32,
    pub even_odd: bool,
    pub clip: Option<[f32; 4]>,
    id: Option<String>,
    ancestors: Arc<[String]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VectorHit<'a> {
    Named(&'a str),
    Unnamed,
    Miss,
}

impl VectorScene {
    pub fn from_svg(source: &str) -> Option<Self> {
        if source.len() > MAX_SOURCE {
            return None;
        }
        let xml = usvg::roxmltree::Document::parse(source).ok()?;
        // Without a viewBox, usvg replaces percentage/missing dimensions with the
        // artwork bounds. The editor instead supplies a fixed image viewport.
        let root = xml.root_element();
        if root.attribute("viewBox").is_none()
            && ["width", "height"].iter().any(|name| {
                root.attribute(*name)
                    .is_none_or(|value| value.trim().ends_with('%'))
            })
        {
            return None;
        }
        let mut ids = std::collections::HashMap::new();
        for node in xml.descendants().filter(|n| n.is_element()) {
            if let Some(id) = node.attribute("id")
                && ids.insert(id, node.tag_name().name()).is_some()
            {
                return None;
            }
        }
        let mut count = 0;
        let mut has_text = false;
        for node in xml.descendants().filter(|n| n.is_element()) {
            count += 1;
            if count > MAX_NODES {
                return None;
            }
            if !matches!(
                node.tag_name().name(),
                "svg"
                    | "g"
                    | "defs"
                    | "clipPath"
                    | "rect"
                    | "circle"
                    | "ellipse"
                    | "line"
                    | "polyline"
                    | "polygon"
                    | "path"
                    | "text"
                    | "tspan"
                    | "title"
                    | "desc"
            ) {
                return None;
            }
            has_text |= node.tag_name().name() == "text";
            for attr in node.attributes() {
                let name = attr.name();
                let value = attr.value();
                if matches!(
                    name,
                    "filter"
                        | "mask"
                        | "mix-blend-mode"
                        | "isolation"
                        | "marker"
                        | "marker-start"
                        | "marker-mid"
                        | "marker-end"
                        | "vector-effect"
                        | "href"
                ) || name.starts_with("on")
                    || value.contains("url(") && name != "clip-path"
                {
                    return None;
                }
                if name == "shape-rendering" && !matches!(value, "auto" | "geometricPrecision") {
                    return None;
                }
                if name == "style" && !supported_style(value) {
                    return None;
                }
                if name == "clip-path" {
                    let id = value.strip_prefix("url(#")?.strip_suffix(')')?;
                    if ids.get(id) != Some(&"clipPath") {
                        return None;
                    }
                }
            }
        }
        static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
        let mut options = usvg::Options {
            image_href_resolver: usvg::ImageHrefResolver {
                resolve_data: Box::new(|_, _, _| None),
                resolve_string: Box::new(|_, _| None),
            },
            ..Default::default()
        };
        if has_text {
            options.fontdb = FONTS
                .get_or_init(|| {
                    let mut db = usvg::fontdb::Database::new();
                    db.load_system_fonts();
                    Arc::new(db)
                })
                .clone();
        }
        let tree = usvg::Tree::from_str(source, &options).ok()?;
        // Rendering stretches a scene to the editor's frame dimensions. Only use
        // it when usvg resolved precisely the same viewport as the editor.
        let frame = super::parse_frame(source, super::FrameKind::Svg).size;
        if tree.size().width() != frame.width as f32 || tree.size().height() != frame.height as f32
        {
            return None;
        }
        let mut scene = Self {
            size: [tree.size().width(), tree.size().height()],
            shapes: Vec::new(),
            segments: 0,
        };
        scene.group(tree.root(), Transform::identity(), None, &[], None)?;
        Some(scene)
    }

    fn group(
        &mut self,
        group: &usvg::Group,
        parent: Transform,
        inherited_clip: Option<[f32; 4]>,
        ancestors: &[String],
        text_id: Option<&str>,
    ) -> Option<()> {
        if group.opacity().get() != 1.0
            || group.blend_mode() != usvg::BlendMode::Normal
            || group.mask().is_some()
            || !group.filters().is_empty()
            || group.isolate()
        {
            return None;
        }
        if ancestors.len() > 128 {
            return None;
        }
        let mut current = ancestors.to_vec();
        if !group.id().is_empty() && !current.iter().any(|id| id == group.id()) {
            current.push(group.id().to_owned());
        }
        let transform = parent.pre_concat(group.transform());
        let clip = if let Some(cp) = group.clip_path() {
            let rect = clip_rect(cp, transform)?;
            Some(if let Some(prior) = inherited_clip {
                intersect(prior, rect)
            } else {
                rect
            })
        } else {
            inherited_clip
        };
        for node in group.children() {
            match node {
                usvg::Node::Group(g) => self.group(g, transform, clip, &current, text_id)?,
                usvg::Node::Text(t) => {
                    if t.flattened().children().is_empty() && !t.chunks().is_empty() {
                        return None;
                    }
                    let mut text_ancestors = current.clone();
                    if !t.id().is_empty() {
                        text_ancestors.push(t.id().to_owned());
                    }
                    let leaf = if t.id().is_empty() {
                        text_id
                    } else {
                        Some(t.id())
                    };
                    self.group(t.flattened(), transform, clip, &text_ancestors, leaf)?;
                }
                usvg::Node::Path(p) => self.path(p, transform, clip, &current, text_id)?,
                usvg::Node::Image(_) => return None,
            }
        }
        Some(())
    }

    fn path(
        &mut self,
        path: &usvg::Path,
        transform: Transform,
        clip: Option<[f32; 4]>,
        ancestors: &[String],
        text_id: Option<&str>,
    ) -> Option<()> {
        if !path.is_visible() {
            return Some(());
        }
        let input_segments = path.data().segments().count();
        if input_segments > MAX_SEGMENTS {
            return None;
        }
        let id = if !path.id().is_empty() {
            Some(path.id())
        } else {
            text_id
        };
        let ancestors: Arc<[String]> = ancestors.into();
        let fill = || -> Option<Option<VectorShape>> {
            let Some(fill) = path.fill() else {
                return Some(None);
            };
            let rgba = color(fill.paint(), fill.opacity().to_u8())?;
            Some(Some(VectorShape {
                path: path.data().clone().transform(transform)?,
                rgba,
                even_odd: fill.rule() == usvg::FillRule::EvenOdd,
                clip,
                id: id.map(str::to_owned),
                ancestors: ancestors.clone(),
            }))
        };
        let stroke = || -> Option<Option<VectorShape>> {
            let Some(stroke) = path.stroke() else {
                return Some(None);
            };
            let rgba = color(stroke.paint(), stroke.opacity().to_u8())?;
            if let Some(dash) = stroke.dasharray() {
                let min = dash.iter().copied().filter(|v| *v > 0.0).reduce(f32::min)?;
                let bounds = path.data().bounds();
                let estimate = (bounds.width() + bounds.height()) * input_segments as f32 / min;
                if !estimate.is_finite() || estimate > MAX_SEGMENTS as f32 {
                    return None;
                }
            }
            // 8x canvas zoom at 2x pixel density. Include the document's own
            // transform and a conservative shear factor in the stroker tolerance.
            let scale = usvg::tiny_skia_path::PathStroker::compute_resolution_scale(&transform)
                .max(1.0)
                * 16.0
                * std::f32::consts::SQRT_2;
            // Extreme transforms would make outline construction unbounded.
            if !scale.is_finite() || scale > 256.0 {
                return None;
            }
            // tiny-skia outlines a centerline; dashes are applied separately before stroking.
            let style = stroke.to_tiny_skia();
            let dashed;
            let centerline = if let Some(dash) = &style.dash {
                dashed = path.data().dash(dash, scale)?;
                &dashed
            } else {
                path.data()
            };
            let outline = centerline.stroke(&style, scale)?;
            Some(Some(VectorShape {
                path: outline.transform(transform)?,
                rgba,
                even_odd: false,
                clip,
                id: id.map(str::to_owned),
                ancestors: ancestors.clone(),
            }))
        };
        let (a, b) = if path.paint_order() == usvg::PaintOrder::FillAndStroke {
            (fill()?, stroke()?)
        } else {
            (stroke()?, fill()?)
        };
        for shape in [a, b].into_iter().flatten() {
            self.segments = self.segments.checked_add(shape.path.segments().count())?;
            if self.segments > MAX_SEGMENTS {
                return None;
            }
            self.shapes.push(shape);
        }
        (self.shapes.len() <= MAX_SHAPES).then_some(())
    }
    /// Finds the topmost visible painted leaf in root scene coordinates.
    pub fn hit(&self, point: [f32; 2]) -> VectorHit<'_> {
        for shape in self.shapes.iter().rev() {
            if shape.rgba & 0xff == 0 || !contains(shape, point) {
                continue;
            }
            return match shape.id.as_deref() {
                Some(id) => VectorHit::Named(id),
                None => VectorHit::Unnamed,
            };
        }
        VectorHit::Miss
    }

    /// Union of visible painted geometry belonging to an SVG id or its descendants.
    pub fn bounds_for_id(&self, id: &str) -> Option<[f32; 4]> {
        let mut result: Option<[f32; 4]> = None;
        for shape in &self.shapes {
            if shape.rgba & 0xff == 0
                || (shape.id.as_deref() != Some(id)
                    && !shape.ancestors.iter().any(|ancestor| ancestor == id))
            {
                continue;
            }
            let b = shape.path.bounds();
            let mut rect = [b.x(), b.y(), b.width(), b.height()];
            if let Some(clip) = shape.clip {
                rect = intersect(rect, clip);
            }
            if rect[2] <= 0.0 || rect[3] <= 0.0 {
                continue;
            }
            result = Some(match result {
                None => rect,
                Some(a) => {
                    let x = a[0].min(rect[0]);
                    let y = a[1].min(rect[1]);
                    [
                        x,
                        y,
                        (a[0] + a[2]).max(rect[0] + rect[2]) - x,
                        (a[1] + a[3]).max(rect[1] + rect[3]) - y,
                    ]
                }
            });
        }
        result
    }
}

fn within(rect: [f32; 4], p: [f32; 2]) -> bool {
    rect[2] > 0.0
        && rect[3] > 0.0
        && p[0] >= rect[0]
        && p[1] >= rect[1]
        && p[0] <= rect[0] + rect[2]
        && p[1] <= rect[1] + rect[3]
}

fn contains(shape: &VectorShape, point: [f32; 2]) -> bool {
    if !point.iter().all(|v| v.is_finite()) {
        return false;
    }
    if shape.clip.is_some_and(|r| !within(r, point)) {
        return false;
    }
    let b = shape.path.bounds();
    if !within([b.x(), b.y(), b.width(), b.height()], point) {
        return false;
    }
    let mut path = BezPath::new();
    // SVG fills close each subpath, including those without an explicit Z.
    let mut open = false;
    for segment in shape.path.segments() {
        match segment {
            PathSegment::MoveTo(p) => {
                if open {
                    path.close_path();
                }
                path.move_to((p.x as f64, p.y as f64));
                open = true;
            }
            PathSegment::LineTo(p) => path.line_to((p.x as f64, p.y as f64)),
            PathSegment::QuadTo(a, b) => {
                path.quad_to((a.x as f64, a.y as f64), (b.x as f64, b.y as f64))
            }
            PathSegment::CubicTo(a, b, c) => path.curve_to(
                (a.x as f64, a.y as f64),
                (b.x as f64, b.y as f64),
                (c.x as f64, c.y as f64),
            ),
            PathSegment::Close => {
                path.close_path();
                open = false;
            }
        }
    }
    if open {
        path.close_path();
    }
    let winding = path.winding(Point::new(point[0] as f64, point[1] as f64));
    if shape.even_odd {
        winding % 2 != 0
    } else {
        winding != 0
    }
}

// CSS geometry, effects, and unknown declarations must use the complete renderer.
fn supported_style(style: &str) -> bool {
    style
        .split(';')
        .filter(|s| !s.trim().is_empty())
        .all(|item| {
            let Some((name, value)) = item.split_once(':') else {
                return false;
            };
            let name = name.trim();
            let value = value.trim();
            matches!(
                name,
                "fill"
                    | "fill-opacity"
                    | "fill-rule"
                    | "stroke"
                    | "stroke-opacity"
                    | "stroke-width"
                    | "stroke-linecap"
                    | "stroke-linejoin"
                    | "stroke-miterlimit"
                    | "stroke-dasharray"
                    | "stroke-dashoffset"
                    | "paint-order"
                    | "opacity"
                    | "color"
                    | "display"
                    | "visibility"
                    | "font-family"
                    | "font-size"
                    | "font-style"
                    | "font-weight"
                    | "text-anchor"
                    | "letter-spacing"
                    | "word-spacing"
            ) && !value.to_ascii_lowercase().contains("url(")
                && !value.contains('!')
        })
}

fn color(paint: &usvg::Paint, alpha: u8) -> Option<u32> {
    let usvg::Paint::Color(c) = paint else {
        return None;
    };
    Some(u32::from_be_bytes([c.red, c.green, c.blue, alpha]))
}

fn intersect(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let x = a[0].max(b[0]);
    let y = a[1].max(b[1]);
    [
        x,
        y,
        ((a[0] + a[2]).min(b[0] + b[2]) - x).max(0.0),
        ((a[1] + a[3]).min(b[1] + b[3]) - y).max(0.0),
    ]
}

fn clip_rect(clip: &usvg::ClipPath, parent: Transform) -> Option<[f32; 4]> {
    if clip.clip_path().is_some() {
        return None;
    }
    let root = clip.root();
    let [usvg::Node::Path(path)] = root.children() else {
        return None;
    };
    let transform = parent
        .pre_concat(clip.transform())
        .pre_concat(root.transform());
    let transformed = path.data().clone().transform(transform)?;
    let segments: Vec<_> = transformed.segments().take(6).collect();
    let [
        PathSegment::MoveTo(a),
        PathSegment::LineTo(b),
        PathSegment::LineTo(c),
        PathSegment::LineTo(d),
        PathSegment::Close,
    ] = segments.as_slice()
    else {
        return None;
    };
    let bounds = transformed.bounds();
    let points = [a, b, c, d];
    if points.iter().any(|p| {
        !(p.x == bounds.left() || p.x == bounds.right())
            || !(p.y == bounds.top() || p.y == bounds.bottom())
    }) {
        return None;
    }
    for i in 0..4 {
        let p = points[i];
        let q = points[(i + 1) % 4];
        if (p.x == q.x) == (p.y == q.y) {
            return None;
        }
    }
    Some([bounds.x(), bounds.y(), bounds.width(), bounds.height()])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picks_visible_dashes_and_implicitly_closed_subpaths() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
          <path id="dash" d="M0 60h80" fill="none" stroke="black" stroke-width="4" stroke-dasharray="10 10"/>
          <path id="triangles" d="M0 0L40 0L40 40 M50 0L90 0L90 40"/>
        </svg>"#;
        let scene = VectorScene::from_svg(svg).unwrap();
        assert_eq!(scene.hit([5., 60.]), VectorHit::Named("dash"));
        assert_eq!(scene.hit([15., 60.]), VectorHit::Miss);
        for x in [0., 50.] {
            assert_eq!(scene.hit([x + 32., 10.]), VectorHit::Named("triangles"));
            assert_eq!(scene.hit([x + 4., 32.]), VectorHit::Miss);
        }
    }

    #[test]
    fn shapes_strokes_order_and_transform() {
        let src = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><g transform="translate(10 20)"><rect width="20" height="10" fill="#123456" stroke="red" stroke-width="2" paint-order="stroke fill"/></g></svg>"##;
        let scene = VectorScene::from_svg(src).unwrap();
        assert_eq!(scene.size, [100., 100.]);
        assert_eq!(scene.shapes.len(), 2);
        assert_eq!(scene.shapes[0].rgba, 0xff0000ff);
        assert_eq!(scene.shapes[1].rgba, 0x123456ff);
        assert_eq!(scene.shapes[1].path.bounds().x(), 10.);
    }
    #[test]
    fn styles_text_and_transformed_clip() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><defs><clipPath id="c"><rect x="1" y="2" width="10" height="20"/></clipPath></defs><g transform="translate(10 20)" clip-path="url(#c)"><rect width="20" height="20" style="fill:#123456;stroke:#ff0000;stroke-width:2"/><text x="0" y="10" font-size="8">Hi</text></g></svg>"##;
        let scene = VectorScene::from_svg(svg).unwrap();
        assert!(scene.shapes.len() >= 3);
        assert!(
            scene
                .shapes
                .iter()
                .all(|s| s.clip == Some([11., 22., 10., 20.]))
        );
        assert!(
            VectorScene::from_svg(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><rect style="x:10px"/></svg>"#
            )
            .is_none()
        );
        assert!(VectorScene::from_svg(r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><rect shape-rendering="crispEdges"/></svg>"#).is_none());
    }
    #[test]
    fn picking_respects_curves_strokes_holes_and_unnamed_overlays() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><line id="line" x1="10" y1="20" x2="80" y2="20" stroke="black" stroke-width="6"/><ellipse id="ellipse" cx="40" cy="60" rx="20" ry="10"/><path id="ring" fill-rule="evenodd" d="M 10 100 H 70 V 160 H 10 Z M 20 110 H 60 V 150 H 20 Z"/><path id="curve" d="M 150 100 C 190 100 190 190 150 190 Z"/><rect x="35" y="55" width="4" height="4"/></svg>"##;
        let scene = VectorScene::from_svg(svg).unwrap();
        assert_eq!(scene.hit([30., 20.]), VectorHit::Named("line"));
        assert_eq!(scene.hit([45., 60.]), VectorHit::Named("ellipse"));
        assert_eq!(scene.hit([36., 56.]), VectorHit::Unnamed);
        assert_eq!(scene.hit([15., 105.]), VectorHit::Named("ring"));
        assert_eq!(scene.hit([30., 120.]), VectorHit::Miss);
        assert_eq!(scene.hit([175., 145.]), VectorHit::Named("curve"));
        assert_eq!(scene.hit([45., 80.]), VectorHit::Miss);
    }

    #[test]
    fn picking_clipped_and_text_ancestor_bounds() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><defs><clipPath id="clip"><rect x="20" y="10" width="20" height="20"/></clipPath></defs><rect id="under" x="0" y="0" width="80" height="50"/><g id="group" clip-path="url(#clip)"><rect id="over" x="0" y="0" width="80" height="50"/></g><g id="text-group"><text id="label" x="90" y="50" font-size="24">Hello</text></g></svg>"##;
        let scene = VectorScene::from_svg(svg).unwrap();
        assert_eq!(scene.hit([25., 15.]), VectorHit::Named("over"));
        assert_eq!(scene.hit([10., 15.]), VectorHit::Named("under"));
        assert_eq!(scene.bounds_for_id("group"), Some([20., 10., 20., 20.]));
        let bounds = scene.bounds_for_id("label").unwrap();
        assert_eq!(scene.bounds_for_id("text-group"), Some(bounds));
        assert!(
            (bounds[0] as u32..(bounds[0] + bounds[2]).ceil() as u32).any(|x| (bounds[1] as u32
                ..(bounds[1] + bounds[3]).ceil() as u32)
                .any(|y| scene.hit([x as f32 + 0.5, y as f32 + 0.5]) == VectorHit::Named("label")))
        );
    }
    #[test]
    fn implicit_and_mixed_viewports_fall_back_when_editor_dimensions_differ() {
        for svg in [
            r#"<svg xmlns="http://www.w3.org/2000/svg"><rect x="10" y="10" width="20" height="20"/></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100%"><rect width="20" height="20"/></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="50%" height="200" viewBox="0 0 400 200"><rect width="20" height="20"/></svg>"#,
        ] {
            assert!(VectorScene::from_svg(svg).is_none(), "{svg}");
        }
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100%" height="100%" viewBox="0 0 400 200"><rect width="20" height="20"/></svg>"#;
        assert_eq!(VectorScene::from_svg(svg).unwrap().size, [400., 200.]);
    }

    #[test]
    fn circular_stroke_is_precise_at_retina_eight_x() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><circle cx="100" cy="100" r="50" fill="none" stroke="black" stroke-width="10"/></svg>"#;
        let scene = VectorScene::from_svg(svg).unwrap();
        let mut previous = (0.0_f32, 0.0_f32);
        let mut tested = 0;
        for segment in scene.shapes[0].path.segments() {
            match segment {
                PathSegment::MoveTo(p) | PathSegment::LineTo(p) => previous = (p.x, p.y),
                PathSegment::CubicTo(a, b, c) => {
                    for step in 0..=16 {
                        let t = step as f32 / 16.0;
                        let u = 1.0 - t;
                        let x = u * u * u * previous.0
                            + 3.0 * u * u * t * a.x
                            + 3.0 * u * t * t * b.x
                            + t * t * t * c.x;
                        let y = u * u * u * previous.1
                            + 3.0 * u * u * t * a.y
                            + 3.0 * u * t * t * b.y
                            + t * t * t * c.y;
                        let radius = (x - 100.0).hypot(y - 100.0);
                        let error = (radius - 45.0).abs().min((radius - 55.0).abs());
                        assert!(
                            error * 16.0 < 1.0,
                            "stroke error {} physical pixels",
                            error * 16.0
                        );
                        tested += 1;
                    }
                    previous = (c.x, c.y);
                }
                PathSegment::QuadTo(a, p) => {
                    for step in 0..=16 {
                        let t = step as f32 / 16.0;
                        let u = 1.0 - t;
                        let x = u * u * previous.0 + 2.0 * u * t * a.x + t * t * p.x;
                        let y = u * u * previous.1 + 2.0 * u * t * a.y + t * t * p.y;
                        let radius = (x - 100.0).hypot(y - 100.0);
                        let error = (radius - 45.0).abs().min((radius - 55.0).abs());
                        assert!(
                            error * 16.0 < 1.0,
                            "stroke error {} physical pixels",
                            error * 16.0
                        );
                        tested += 1;
                    }
                    previous = (p.x, p.y);
                }
                PathSegment::Close => (),
            }
        }
        assert!(tested > 0);
    }

    #[test]
    fn extreme_stroke_transform_uses_fallback() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><path transform="scale(100)" d="M0 0 C 0 2 2 2 2 0" fill="none" stroke="black"/></svg>"#;
        assert!(VectorScene::from_svg(svg).is_none());
    }
    #[test]
    fn rectangular_clips_and_fallbacks() {
        let src = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><defs><clipPath id="c"><rect x="5" y="6" width="20" height="30"/></clipPath></defs><circle cx="10" cy="10" r="9" clip-path="url(#c)"/></svg>"##;
        assert_eq!(
            VectorScene::from_svg(src).unwrap().shapes[0].clip,
            Some([5., 6., 20., 30.])
        );
        for unsupported in [
            "<image href='file:///tmp/x'/>",
            "<script/>",
            "<foreignObject/>",
            "<animate/>",
            "<rect style='filter:blur(1px)'/>",
            "<linearGradient id='g'/>",
        ] {
            assert!(
                VectorScene::from_svg(&format!(
                    "<svg xmlns='http://www.w3.org/2000/svg' width='100' height='100'>{unsupported}</svg>"
                ))
                .is_none()
            );
        }
        assert!(VectorScene::from_svg(&"x".repeat(MAX_SOURCE + 1)).is_none());
    }
}
