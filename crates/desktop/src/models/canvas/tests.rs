use super::*;

fn size(w: f64, h: f64) -> FrameSize {
    FrameSize {
        width: w,
        height: h,
    }
}

#[test]
fn a_frames_size_comes_from_svg_attributes_its_viewbox_html_meta_or_the_default() {
    for (markup, kind, expected) in [
        (
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="620px" height="480"/>"#,
            FrameKind::Svg,
            size(620.0, 480.0),
        ),
        (
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100%" viewBox="0 0 1440 720"/>"#,
            FrameKind::Svg,
            size(1440.0, 720.0),
        ),
        (
            r#"<html><head><meta name="frame-size" content="1280x800"></head><body></body></html>"#,
            FrameKind::Html,
            size(1280.0, 800.0),
        ),
        (
            "<html><body><p>x</p></body></html>",
            FrameKind::Html,
            DEFAULT_FRAME_SIZE,
        ),
    ] {
        assert_eq!(parse_frame(markup, kind).size, expected);
    }
    assert_eq!(
        parse_frame("<svg", FrameKind::Svg),
        ParsedFrame {
            size: DEFAULT_FRAME_SIZE,
            layers: vec![],
            links: vec![]
        }
    );
}

#[test]
fn layers_extract_svg_attributes_decode_html_and_skip_scripts_and_styles() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
    <style>.a{}</style><script>alert(1)</script>
    <g data-name="Hero"><rect id="Shot" x="10" y="20" width="30" height="40" rx="6" fill="#126fd4" opacity="0.5"/>
    <text>Bots that ship</text><circle cx="50" cy="50" r="5" stroke="#000"/></g></svg>"##;
    let layers = parse_frame(svg, FrameKind::Svg).layers;
    assert_eq!(
        layers.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(),
        ["Hero"]
    );
    assert_eq!(layers[0].kind, LayerKind::Group);
    let children: Vec<_> = layers[0]
        .children
        .iter()
        .map(|l| (l.name.as_str(), l.kind))
        .collect();
    assert_eq!(
        children,
        [
            ("Shot", LayerKind::Shape),
            ("Bots that ship", LayerKind::Text),
            ("circle", LayerKind::Shape)
        ]
    );
    assert_eq!(
        find_layer(&layers, "0.0").unwrap().props,
        LayerProps {
            x: Some(10.0),
            y: Some(20.0),
            width: Some(30.0),
            height: Some(40.0),
        }
    );
    assert_eq!(
        find_layer(&layers, "0.2").unwrap().props,
        LayerProps {
            x: Some(45.0),
            y: Some(45.0),
            width: Some(10.0),
            height: Some(10.0)
        }
    );

    let html = parse_frame(
        r#"<html><body><nav aria-label="Nav"><a>Docs</a></nav><script>x()</script></body></html>"#,
        FrameKind::Html,
    );
    assert_eq!(
        html.layers
            .iter()
            .map(|l| l.name.as_str())
            .collect::<Vec<_>>(),
        ["Nav"]
    );
    assert_eq!(html.layers[0].props, LayerProps::default());

    let decoded = parse_frame(
        "<!doctype html><html><body><!-- <p>no</p> --><h1>Tom &amp; Jerry</h1><style>p{}</style><p>A very long paragraph that keeps going on and on</p><img src=x><br></body></html>",
        FrameKind::Html,
    );
    let names: Vec<_> = decoded
        .layers
        .iter()
        .map(|l| (l.name.as_str(), l.kind))
        .collect();
    assert_eq!(
        names,
        [
            ("Tom & Jerry", LayerKind::Text),
            ("A very long paragraph that keep…", LayerKind::Text),
            ("img", LayerKind::Image)
        ]
    );
}

#[test]
fn hostile_markup_is_read_within_bounds() {
    // Deep nesting: layers stop at the depth cap and parsing does not recurse on the input.
    let deep = format!("<svg>{}{}</svg>", "<g>".repeat(5_000), "</g>".repeat(5_000));
    let parsed = parse_frame(&deep, FrameKind::Svg);
    let mut depth = 0;
    let mut layer = parsed.layers.first();
    while let Some(l) = layer {
        depth += 1;
        layer = l.children.first();
    }
    assert_eq!(depth, MAX_DEPTH + 1);

    // Wide markup: at most the layer cap.
    let wide = format!("<svg>{}</svg>", "<rect/>".repeat(MAX_LAYERS + 100));
    fn count(layers: &[Layer]) -> usize {
        layers.iter().map(|l| 1 + count(&l.children)).sum()
    }
    assert_eq!(
        count(&parse_frame(&wide, FrameKind::Svg).layers),
        MAX_LAYERS
    );

    // Broken SVG is an empty frame; unclosed HTML still reads.
    assert!(
        parse_frame("<svg><g></svg>", FrameKind::Svg)
            .layers
            .is_empty()
    );
    assert_eq!(parse_frame("<div><p>Hi", FrameKind::Html).layers.len(), 1);
}

#[test]
fn layers_know_where_their_element_sits_in_the_markup() {
    let svg = r#"<svg width="100" height="100"><g id="Card"><rect x="1" y="2" width="3" height="4"/><text x="5" y="6">Hi</text></g></svg>"#;
    let layers = parse_frame(svg, FrameKind::Svg).layers;
    let card = &layers[0];
    assert_eq!(
        &svg[card.span.start..card.span.stop],
        r#"<g id="Card"><rect x="1" y="2" width="3" height="4"/><text x="5" y="6">Hi</text></g>"#
    );
    assert_eq!(
        &svg[card.span.start..card.span.open_end],
        r#"<g id="Card">"#
    );
    let text = find_layer(&layers, "0.1").unwrap();
    assert_eq!(
        &svg[text.span.start..text.span.stop],
        r#"<text x="5" y="6">Hi</text>"#
    );
    let rect = find_layer(&layers, "0.0").unwrap();
    assert_eq!(
        rect.span.open_end, rect.span.stop,
        "a self-closed element ends with its tag"
    );

    // An HTML element without an end tag ends where HTML ends it: at the next one, or at its
    // parent's end tag.
    let html = "<html><body><ul><li>One<li>Two</ul></body></html>";
    let parsed = parse_frame(html, FrameKind::Html);
    let first = find_layer(&parsed.layers, "0.0").unwrap();
    assert_eq!(&html[first.span.start..first.span.stop], "<li>One");
    let second = find_layer(&parsed.layers, "0.1").unwrap();
    assert_eq!(&html[second.span.start..second.span.stop], "<li>Two");
}

#[test]
fn a_new_read_keeps_a_changed_frames_old_text_and_lists_new_frames() {
    let frame = |path: &str, modified: &str| CanvasFrame {
        path: path.into(),
        page: "Frames".into(),
        name: path.into(),
        kind: FrameKind::Svg,
        bytes: 1,
        modified_at: Some(modified.into()),
    };
    let detail = |frames: Vec<CanvasFrame>| CanvasDetail {
        path: "A.canvas".into(),
        pages: vec![CanvasPage {
            folder: String::new(),
            name: "Frames".into(),
            frames,
        }],
        ..CanvasDetail::default()
    };
    let mut state = CanvasState::default();
    let first = detail(vec![
        frame("A.canvas/a.svg", "1"),
        frame("A.canvas/b.svg", "1"),
    ]);
    assert!(
        state.apply_detail(first.clone()).is_empty(),
        "the first read adds nothing new"
    );
    for f in &first.pages[0].frames {
        let parsed = parse_frame("<svg/>", FrameKind::Svg);
        state.frames.insert(
            frame_key(f),
            FrameContent::Ready {
                content: format!("<svg id='{}'/>", f.name),
                parsed,
            },
        );
    }

    let second = detail(vec![
        frame("A.canvas/a.svg", "2"),
        frame("A.canvas/b.svg", "1"),
        frame("A.canvas/c.svg", "1"),
    ]);
    assert_eq!(state.apply_detail(second), ["A.canvas/c.svg"]);
    assert_eq!(
        state.previous.get("A.canvas/a.svg").map(String::as_str),
        Some("<svg id='A.canvas/a.svg'/>")
    );
    assert!(
        !state.previous.contains_key("A.canvas/b.svg"),
        "an unchanged frame keeps its cache"
    );
    assert_eq!(state.frames.len(), 1);

    let third = detail(vec![frame("A.canvas/b.svg", "1")]);
    assert!(state.apply_detail(third).is_empty());
    assert!(
        state.previous.is_empty(),
        "a frame gone from the canvas is forgotten"
    );
}

#[test]
fn svg_edits_preserve_markup_escape_values_and_apply_frame_geometry() {
    use super::edit::{
        Property, ShapeKind, add_shape, delete_layer, hit_test, inspect, move_layer, set_property,
    };
    let src = r##"<svg width="100" height="100"><!--keep--><rect id='r' data-other="a > b" x = '1' y="2" width="30" height="40" fill="#fff"/><text x="2" y="5">A &amp; B</text></svg>"##;
    let moved = set_property(src, "0", Property::X, "8").unwrap();
    assert_eq!(moved, src.replacen("x = '1'", "x = '8'", 1));
    let named = set_property(&moved, "0", Property::Name, "A & \"B\"").unwrap();
    assert!(named.contains("data-name=\"A &amp; &quot;B&quot;\""));
    let text = set_property(&named, "1", Property::Text, "<new> & old").unwrap();
    assert_eq!(
        inspect(&text, "1").unwrap().text.as_deref(),
        Some("<new> & old")
    );
    assert!(
        delete_layer(&text, "0")
            .unwrap()
            .contains("<!--keep--><text")
    );

    let geom = r#"<svg width="100" height="100" viewBox="0 0 100 100"><rect x="0" y="0" width="80" height="80"/><ellipse cx="50" cy="50" rx="20" ry="10"/></svg>"#;
    assert_eq!(hit_test(geom, 50.0, 50.0).as_deref(), Some("1"));
    assert_eq!(hit_test(geom, 31.0, 41.0).as_deref(), Some("0"));
    let resized = set_property(geom, "1", Property::Width, "60").unwrap();
    let moved = move_layer(&resized, "1", 10.0, 5.0).unwrap();
    let p = inspect(&moved, "1").unwrap();
    assert_eq!(
        (p.x, p.y, p.width, p.height),
        (Some(40.0), Some(45.0), Some(60.0), Some(20.0))
    );
    let (new, id) = add_shape("<svg/>", ShapeKind::Text, 3.0, 4.0).unwrap();
    assert_eq!(inspect(&new, &id).unwrap().text.as_deref(), Some("Text"));
}

#[test]
fn svg_edits_reject_ambiguous_geometry_and_malformed_attributes() {
    use super::edit::{Property, hit_test, inspect, move_layer, set_property};
    for src in [
        r#"<svg><g transform="translate(2)"><rect width="10" height="10"/></g></svg>"#,
        r#"<svg width="100" height="100" viewBox="10 10 100 100"><rect width="10" height="10"/></svg>"#,
        r#"<svg><rect style="x:4px" width="10" height="10"/></svg>"#,
    ] {
        let id = if src.contains("<g ") { "0.0" } else { "0" };
        assert!(!inspect(src, id).unwrap().geometry_editable);
        assert!(move_layer(src, id, 1.0, 1.0).is_err());
        assert!(hit_test(src, 5.0, 5.0).is_none());
    }
    let duplicate = r#"<svg><rect x="1" x="2" width="2" height="2"/></svg>"#;
    assert!(set_property(duplicate, "0", Property::X, "3").is_err());
    let plain = r#"<svg><rect width="10" height="10"/></svg>"#;
    assert!(set_property(plain, "0", Property::Width, "-1").is_err());
    assert!(set_property(plain, "0", Property::X, "NaN").is_err());
}

#[test]
fn svg_hit_testing_respects_corners_clips_overlays_text_and_unpainted_fills() {
    use super::edit::{Property, hit_test, inspect, set_property};
    for (src, x, y, expected) in [
        (
            r#"<svg><rect width="100" height="100"/><rect x="10" y="10" width="40" height="20" rx="10"/></svg>"#,
            30.0,
            20.0,
            Some("1"),
        ),
        (
            r#"<svg><rect width="100" height="100"/><rect x="10" y="10" width="40" height="20" rx="10"/></svg>"#,
            10.0,
            10.0,
            Some("0"),
        ),
        (
            r#"<svg><rect width="100" height="100"/><path d="M0 0h10v10z"/></svg>"#,
            5.0,
            5.0,
            None,
        ),
        (
            r#"<svg><rect width="100" height="100"/><rect width="10" height="10" stroke="red"/></svg>"#,
            5.0,
            5.0,
            None,
        ),
        (
            r#"<svg><rect width="100" height="100"/><g clip-path="url(#crop)"><ellipse cx="80" cy="80" rx="10" ry="10"/></g></svg>"#,
            20.0,
            20.0,
            Some("0"),
        ),
        (
            r#"<svg><rect width="100" height="100"/><g clip-path="url(#crop)"><ellipse cx="80" cy="80" rx="10" ry="10"/></g></svg>"#,
            80.0,
            80.0,
            None,
        ),
    ] {
        assert_eq!(hit_test(src, x, y).as_deref(), expected, "{src}");
    }
    let clipped = r#"<svg><rect width="100" height="100"/><g clip-path="url(#crop)"><ellipse cx="80" cy="80" rx="10" ry="10"/></g></svg>"#;
    assert!(!inspect(clipped, "1.0").unwrap().geometry_editable);

    let text_svg = r#"<svg><ellipse cx="50" cy="50" rx="20" ry="10"/><text x="0" y="400" font-size="20">Footer</text></svg>"#;
    assert_eq!(hit_test(text_svg, 50.0, 50.0).as_deref(), Some("0"));
    assert_eq!(hit_test(text_svg, 50.0, 400.0), None);
    let parsed = parse_frame(text_svg, FrameKind::Svg);
    assert_eq!(
        parsed.layers[0].props,
        LayerProps {
            x: Some(30.0),
            y: Some(40.0),
            width: Some(40.0),
            height: Some(20.0)
        }
    );
    let unknown = text_svg.replace("font-size=\"20\"", "font-size=\"2em\"");
    assert_eq!(hit_test(&unknown, 50.0, 50.0), None);

    let unpainted = r#"<svg><rect width="10" height="10"/><g fill="none"><rect width="10" height="10"/></g></svg>"#;
    assert_eq!(hit_test(unpainted, 5.0, 5.0).as_deref(), Some("0"));
    let filled = set_property(unpainted, "1.0", Property::Fill, "red").unwrap();
    assert_eq!(hit_test(&filled, 5.0, 5.0).as_deref(), Some("1.0"));
}
