use std::collections::BTreeMap;

use serde_json::json;

use super::*;
use crate::models::space_pages::Load;

fn experiment(id: &str, parent: Option<&str>, metrics: &[(&str, f64)]) -> ResearchExperiment {
    ResearchExperiment {
        id: id.into(),
        project_id: "p".into(),
        parent_id: parent.map(Into::into),
        title: id.into(),
        branch_name: Some(format!("orx/{id}")),
        conversation_id: format!("c-{id}"),
        status: "planned".into(),
        metrics: metrics.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect::<BTreeMap<_, _>>(),
        created_at: "2026-11-28T10:00:00Z".into(),
        updated_at: "2026-11-28T10:00:00Z".into(),
        ..Default::default()
    }
}

fn run(status: &str) -> ResearchRun {
    ResearchRun { id: status.into(), status: status.into(), ..Default::default() }
}

#[test]
fn reads_the_server_wire_shapes() {
    let detail: ResearchExperimentDetail = serde_json::from_value(json!({
        "experiment": { "id": "e1", "projectId": "p1", "parentId": null, "title": "Ask first", "hypothesis": "h",
            "command": "uv run eval.py", "baseBranch": "main", "branchName": "orx/ask", "conversationId": "c1",
            "missionId": "research-e1", "status": "running", "summary": "", "metrics": { "success": 75.1 },
            "runCount": 1, "activeRunId": "run1", "activeRunState": "running",
            "createdAt": "2026-11-28T10:00:00Z", "updatedAt": "2026-11-28T10:00:00Z" },
        "project": { "id": "p1", "name": "Oversight", "path": "/r/o", "defaultBranch": "main", "primaryMetric": "success",
            "experimentCount": 1, "liveRunCount": 1, "paperCount": 0, "createdAt": "", "updatedAt": "" },
        "parent": null,
        "runs": [{ "id": "r1", "experimentId": "e1", "label": "r-0412", "backend": "modal", "status": "running",
            "sessionsDone": 26, "sessionsTotal": 40, "metrics": { "success": 75.1 }, "series": [60.0, 70.0],
            "createdAt": "", "updatedAt": "", "finishedAt": null }],
        "papers": [{ "id": "pa", "projectId": "p1", "experimentId": "e1", "title": "T", "source": "arXiv 2026",
            "url": "https://arxiv.org/abs/1", "quote": "q", "createdAt": "" }],
        "teamMessages": []
    }))
    .unwrap();
    assert_eq!(detail.experiment.branch_name.as_deref(), Some("orx/ask"));
    assert_eq!(detail.runs[0].sessions_total, Some(40));
    let list: ResearchProjectList = serde_json::from_value(json!({ "items": [] })).unwrap();
    assert!(list.items.is_empty());
}

#[test]
fn experiment_tree_puts_each_child_under_its_parent_depth_first() {
    let all = [
        experiment("base", None, &[]),
        experiment("other-root", None, &[]),
        experiment("ask", Some("base"), &[]),
        experiment("ask-uncertain", Some("ask"), &[]),
        experiment("orphan", Some("deleted"), &[]),
    ];
    let rows = experiment_tree(&all);
    let got: Vec<(&str, usize)> = rows.iter().map(|r| (r.experiment.id.as_str(), r.depth)).collect();
    assert_eq!(got, [("base", 0), ("ask", 1), ("ask-uncertain", 2), ("other-root", 0), ("orphan", 0)]);
}

#[test]
fn comparison_keeps_experiments_with_the_primary_metric_highest_first() {
    let all = [
        experiment("base", None, &[("success", 58.0)]),
        experiment("ask", Some("base"), &[("success", 75.1)]),
        experiment("none", None, &[("questions", 2.0)]),
    ];
    let rows = comparison(&all, "success");
    assert_eq!(rows.iter().map(|(e, _)| e.id.as_str()).collect::<Vec<_>>(), ["ask", "base"]);
    assert_eq!(comparison_max(&rows, true), 100.0);
}

#[test]
fn metrics_read_as_tiles_with_deltas_against_the_parent() {
    let metrics: BTreeMap<String, f64> =
        [("undo".into(), 0.2), ("success".into(), 75.1), ("questions".into(), 1.8)].into();
    assert_eq!(metric_names(&metrics, "success"), ["success", "questions", "undo"]);
    assert_eq!(format_metric(Some(75.123), true), "75.1%");
    assert_eq!(format_metric(Some(123.4), false), "123");
    assert_eq!(format_metric(None, false), "—");
    assert_eq!(format_delta(Some(75.1), Some(58.0)).as_deref(), Some("+17.1"));
    assert_eq!(format_delta(Some(0.2), Some(1.1)).as_deref(), Some("−0.9"));
    assert_eq!(format_delta(Some(1.0), None), None);
    assert_eq!(metric_label("task_success"), "Task success");
}

#[test]
fn labels_runs_backends_and_statuses() {
    assert_eq!(backend_label("ssh"), "SSH");
    assert_eq!(backend_label("lambda"), "Lambda");
    assert_eq!(run_status_label("oom"), "OOM");
    assert_eq!(experiment_status_label("frozen"), "Frozen");
    assert!(is_live_run(&run("queued")) && is_live_run(&run("running")) && !is_live_run(&run("done")));
}

#[test]
fn titles_a_new_experiment_from_its_prompt() {
    assert_eq!(title_from_prompt("  Test ask-first\nmore"), "Test ask-first");
    assert_eq!(title_from_prompt(""), "Experiment");
    let long = "x".repeat(80);
    let title = title_from_prompt(&long);
    assert_eq!(title.chars().count(), 58);
    assert!(title.ends_with('…'));
}

#[test]
fn defaults_to_the_most_recently_updated_experiment() {
    let mut a = experiment("a", None, &[]);
    let mut b = experiment("b", None, &[]);
    a.updated_at = "2026-11-28T10:00:00Z".into();
    b.updated_at = "2026-11-29T10:00:00Z".into();
    assert_eq!(latest_experiment(&[a, b]).map(|e| e.id.as_str()), Some("b"));
}

#[test]
fn opens_only_web_links_for_papers() {
    assert!(paper_link_ok("https://arxiv.org/abs/1"));
    assert!(paper_link_ok("http://example.org"));
    assert!(!paper_link_ok("file:///etc/passwd"));
    assert!(!paper_link_ok("javascript:alert(1)"));
}

#[test]
fn the_run_button_asks_main_to_run_the_command() {
    assert_eq!(
        run_message("uv run eval.py"),
        "Run the experiment command `uv run eval.py` on its branch and record the run."
    );
}

fn detail(experiments: Vec<ResearchExperiment>) -> ResearchProjectDetail {
    ResearchProjectDetail { project: ResearchProject { id: "p".into(), ..Default::default() }, experiments, ..Default::default() }
}

#[test]
fn the_page_opens_the_first_project_and_its_latest_experiment() {
    let mut page = ResearchPageData::default();
    assert_eq!(page.project_id(), None);
    page.projects = vec![
        ResearchProject { id: "p".into(), ..Default::default() },
        ResearchProject { id: "q".into(), ..Default::default() },
    ];
    assert_eq!(page.project_id().as_deref(), Some("p"));
    let mut old = experiment("old", None, &[]);
    old.updated_at = "2026-11-01T00:00:00Z".into();
    page.project = Load::Ready(detail(vec![old, experiment("new", None, &[])]));
    assert_eq!(page.experiment_id().as_deref(), Some("new"));

    page.select_experiment("old");
    assert_eq!(page.experiment_id().as_deref(), Some("old"));

    page.select_project("q");
    assert_eq!(page.project_id().as_deref(), Some("q"));
    assert_eq!(page.experiment_id(), None, "the old project's detail no longer counts");
    assert_eq!(page.view, ResearchView::Feed);
}

#[test]
fn a_new_experiment_form_and_a_tab_leave_the_feed() {
    let mut page = ResearchPageData::default();
    page.start_new_experiment(Some("base".into()));
    assert_eq!(page.new_experiment, Some(Some("base".into())));
    page.show_view(ResearchView::Compute);
    assert_eq!(page.new_experiment, None);
    assert_eq!(page.view, ResearchView::Compute);
    page.select_experiment("x");
    assert_eq!(page.view, ResearchView::Feed);
}
