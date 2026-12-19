use std::sync::Arc;

use gpui::{
    Bounds, ContentMask, FillOptions, FillRule, IntoElement, PathBuilder, PathStyle, Styled as _,
    canvas, point, px, rgba, size,
};
use usvg::tiny_skia_path::{PathSegment, Point};

use crate::models::canvas::vector::VectorScene;

/// Paint a scene at the size assigned by its parent, retaining detail when zoomed.
pub(super) fn render(scene: Arc<VectorScene>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |frame, (), window, _| {
            let [scene_width, scene_height] = scene.size;
            let width: f32 = frame.size.width.into();
            let height: f32 = frame.size.height.into();
            if !scene_width.is_finite()
                || !scene_height.is_finite()
                || scene_width <= 0.0
                || scene_height <= 0.0
                || !width.is_finite()
                || !height.is_finite()
                || width <= 0.0
                || height <= 0.0
            {
                return;
            }
            let sx = width / scene_width;
            let sy = height / scene_height;
            if !sx.is_finite() || !sy.is_finite() {
                return;
            }
            let map =
                |p: Point| point(frame.origin.x + px(p.x * sx), frame.origin.y + px(p.y * sy));
            let visible = frame.intersect(&window.content_mask().bounds);
            if visible.is_empty() {
                return;
            }
            for shape in &scene.shapes {
                let path_bounds = shape.path.bounds();
                let bounds = Bounds::new(
                    map(Point::from_xy(path_bounds.x(), path_bounds.y())),
                    size(px(path_bounds.width() * sx), px(path_bounds.height() * sy)),
                );
                if !bounds.intersects(&visible) {
                    continue;
                }
                let mut clip = visible;
                if let Some([x, y, w, h]) = shape.clip {
                    if ![x, y, w, h].iter().all(|v| v.is_finite()) || w <= 0.0 || h <= 0.0 {
                        continue;
                    }
                    let shape_clip =
                        Bounds::new(map(Point::from_xy(x, y)), size(px(w * sx), px(h * sy)));
                    clip = clip.intersect(&shape_clip);
                    if clip.is_empty() || !bounds.intersects(&clip) {
                        continue;
                    }
                }
                let fill_rule = if shape.even_odd {
                    FillRule::EvenOdd
                } else {
                    FillRule::NonZero
                };
                let mut builder =
                    PathBuilder::fill().with_style(PathStyle::Fill(FillOptions { fill_rule }));
                for segment in shape.path.segments() {
                    match segment {
                        PathSegment::MoveTo(p) => builder.move_to(map(p)),
                        PathSegment::LineTo(p) => builder.line_to(map(p)),
                        PathSegment::QuadTo(c, p) => builder.curve_to(map(p), map(c)),
                        PathSegment::CubicTo(c1, c2, p) => {
                            builder.cubic_bezier_to(map(p), map(c1), map(c2));
                        }
                        PathSegment::Close => builder.close(),
                    }
                }
                if let Ok(path) = builder.build() {
                    window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                        #[expect(
                            clippy::disallowed_methods,
                            reason = "The artwork supplies its own SVG paint"
                        )]
                        let paint = rgba(shape.rgba);
                        window.paint_path(path, paint);
                    });
                }
            }
        },
    )
    .size_full()
}
