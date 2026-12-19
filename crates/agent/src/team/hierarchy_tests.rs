use super::*;

fn org(pairs: &[(&str, Option<&str>)]) -> Org {
    Org::from_pairs(pairs.iter().map(|(id, to)| (*id, *to)))
}

#[test]
fn missing_or_unknown_manager_means_main() {
    let o = org(&[("main", None), ("pm", None), ("dev", Some("ghost"))]);
    assert_eq!(o.manager_of("pm"), Some("main"));
    assert_eq!(o.manager_of("dev"), Some("main"));
    assert_eq!(o.manager_of("main"), None);
}

#[test]
fn branch_and_manages_follow_reporting_lines() {
    let o = org(&[
        ("main", None),
        ("pm", None),
        ("dev", Some("pm")),
        ("qa", Some("pm")),
        ("intern", Some("dev")),
        ("writer", None),
    ]);
    let branch = o.branch("pm");
    for id in ["pm", "dev", "qa", "intern"] {
        assert!(branch.contains(id), "{id}");
    }
    assert!(!branch.contains("writer"));
    assert!(o.manages("pm", "intern"));
    assert!(o.manages("main", "writer"));
    assert!(o.manages(OPERATOR, "pm"));
    assert!(!o.manages("dev", "qa"), "peers do not manage each other");
    assert!(!o.manages("intern", "dev"), "nobody manages upward");
    assert!(!o.manages("pm", "pm"));
    assert_eq!(o.common_manager("intern", "qa"), "pm");
    assert_eq!(o.common_manager("intern", "writer"), "main");
    assert_eq!(o.chain("intern"), vec!["dev", "pm", "main"]);
}

#[test]
fn reports_to_rejects_cycles_self_and_too_deep() {
    let o = org(&[
        ("main", None),
        ("a", None),
        ("b", Some("a")),
        ("c", Some("b")),
        ("d", Some("c")),
        ("e", None),
    ]);
    assert!(o.check_reports_to("a", "c").is_err(), "cycle");
    assert!(o.check_reports_to("a", "a").is_err());
    assert!(o.check_reports_to("main", "a").is_err());
    assert!(
        o.check_reports_to("e", "d").is_err(),
        "fifth level is too deep"
    );
    assert!(o.check_reports_to("e", "c").is_ok());
    assert!(
        o.check_reports_to("a", "e").is_err(),
        "moving a 4-deep branch down one level"
    );
    assert!(o.check_reports_to("e", "ghost").is_err());
}

#[test]
fn hand_written_cycle_is_cut_back_to_main() {
    let o = org(&[("main", None), ("x", Some("y")), ("y", Some("x"))]);
    assert!(o.chain("x").contains(&"main".to_owned()));
    assert!(o.chain("y").contains(&"main".to_owned()));
}

#[test]
fn uuid_main_is_the_root_even_when_its_slug_changes() {
    let root = "b4da3733-6fb0-4dab-9a26-f80a1be563ee";
    let peer = "b11b7556-4b0d-45d4-8d85-3a651e5b98e1";
    let o = Org::from_pairs_with_main([(root, None), (peer, None)], root);
    assert_eq!(o.manager_of(root), None);
    assert_eq!(o.manager_of(peer), Some(root));
    assert!(o.manages(root, peer));
    assert!(!o.manages("main", peer));
    assert!(o.check_reports_to(root, peer).is_err());
}
