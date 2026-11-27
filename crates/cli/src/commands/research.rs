use clap::Subcommand;
use colored::Colorize;
use serde_json::{Map, Value};

use rushdino_common::{AppError, Result};

use super::{client, print_json};

const EXPERIMENT_STATUSES: &[&str] = &["planned", "running", "done", "failed", "frozen"];
const RUN_STATUSES: &[&str] = &["queued", "running", "done", "failed", "oom", "cancelled"];

#[derive(clap::Args, Debug)]
pub struct ResearchArgs {
    #[command(subcommand)]
    pub action: ResearchAction,
}

/// Inspect Research experiments and record their runs and papers (`/spaces/research`).
#[derive(Subcommand, Debug)]
pub enum ResearchAction {
    /// List Research projects
    Projects {
        #[arg(long)]
        json: bool,
    },
    /// List experiments
    List {
        #[arg(long)]
        project: Option<String>,
        #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(EXPERIMENT_STATUSES))]
        status: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Get one experiment with its runs, papers and team messages
    Get {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Update an experiment's status, title, hypothesis, command or summary
    Update {
        id: String,
        #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(EXPERIMENT_STATUSES))]
        status: Option<String>,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        hypothesis: Option<String>,
        #[arg(long)]
        command: Option<String>,
        #[arg(long)]
        summary: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Record or update a run
    Run {
        #[command(subcommand)]
        action: RunAction,
    },
    /// Record a paper
    Paper {
        #[command(subcommand)]
        action: PaperAction,
    },
}

#[derive(clap::Args, Debug)]
pub struct RunFieldArgs {
    #[arg(long)]
    label: Option<String>,
    /// Where it runs: local, ssh, modal or another short name
    #[arg(long)]
    backend: Option<String>,
    #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(RUN_STATUSES))]
    status: Option<String>,
    /// Sessions finished so far
    #[arg(long)]
    done: Option<i64>,
    /// Sessions planned in all
    #[arg(long)]
    total: Option<i64>,
    /// A metric as name=value; repeatable
    #[arg(long = "metric")]
    metrics: Vec<String>,
    /// The primary metric per session, comma separated
    #[arg(long)]
    series: Option<String>,
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand, Debug)]
pub enum RunAction {
    /// Record a run of an experiment
    Add {
        experiment: String,
        #[command(flatten)]
        fields: RunFieldArgs,
    },
    /// Update a recorded run
    Update {
        id: String,
        #[command(flatten)]
        fields: RunFieldArgs,
    },
}

#[derive(Subcommand, Debug)]
pub enum PaperAction {
    /// Record a paper for a project
    Add {
        project: String,
        #[arg(long)]
        title: String,
        #[arg(long)]
        source: Option<String>,
        #[arg(long)]
        url: Option<String>,
        #[arg(long)]
        quote: Option<String>,
        #[arg(long)]
        experiment: Option<String>,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: ResearchArgs) -> Result<()> {
    let client = client()?;
    match args.action {
        ResearchAction::Projects { json } => {
            let data = client.get("/api/spaces/research/projects").await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("{} No Research projects.", "i".yellow());
            }
            for project in &items {
                println!(
                    "  {} {} {} exp {}",
                    project["name"].as_str().unwrap_or("-").bold(),
                    project["path"].as_str().unwrap_or("-").dimmed(),
                    project["experimentCount"],
                    project["id"].as_str().unwrap_or("-").dimmed(),
                );
            }
        }
        ResearchAction::List {
            project,
            status,
            json,
        } => {
            let mut params = Vec::new();
            if let Some(project) = project {
                params.push(("projectId", project));
            }
            if let Some(status) = status {
                params.push(("status", status));
            }
            let data = client
                .get(&with_query("/api/spaces/research/experiments", &params))
                .await?;
            if json {
                return print_json(&data);
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                println!("{} No Research experiments.", "i".yellow());
            }
            for item in &items {
                print_experiment(item);
            }
        }
        ResearchAction::Get { id, json } => {
            let data = client
                .get(&format!(
                    "/api/spaces/research/experiments/{}",
                    segment(&id)
                ))
                .await?;
            if json {
                return print_json(&data);
            }
            print_experiment(&data["experiment"]);
            for run in data["runs"].as_array().into_iter().flatten() {
                print_run(run);
            }
        }
        ResearchAction::Update {
            id,
            status,
            title,
            hypothesis,
            command,
            summary,
            json,
        } => {
            let mut body = Map::new();
            for (key, value) in [
                ("status", status),
                ("title", title),
                ("hypothesis", hypothesis),
                ("command", command),
                ("summary", summary),
            ] {
                if let Some(value) = value {
                    body.insert(key.into(), Value::String(value));
                }
            }
            if body.is_empty() {
                return Err(AppError::Validation("no fields to update".into()));
            }
            let data = client
                .patch(
                    &format!("/api/spaces/research/experiments/{}", segment(&id)),
                    Value::Object(body),
                )
                .await?;
            if json {
                return print_json(&data);
            }
            print_experiment(&data);
        }
        ResearchAction::Run { action } => {
            let (data, json) = match action {
                RunAction::Add { experiment, fields } => {
                    let json = fields.json;
                    let body = run_body(fields)?;
                    let path = format!(
                        "/api/spaces/research/experiments/{}/runs",
                        segment(&experiment)
                    );
                    (client.post(&path, body).await?, json)
                }
                RunAction::Update { id, fields } => {
                    let json = fields.json;
                    let body = run_body(fields)?;
                    if body.as_object().is_some_and(Map::is_empty) {
                        return Err(AppError::Validation("no fields to update".into()));
                    }
                    let path = format!("/api/spaces/research/runs/{}", segment(&id));
                    (client.patch(&path, body).await?, json)
                }
            };
            if json {
                return print_json(&data);
            }
            print_run(&data);
        }
        ResearchAction::Paper {
            action:
                PaperAction::Add {
                    project,
                    title,
                    source,
                    url,
                    quote,
                    experiment,
                    json,
                },
        } => {
            let mut body = Map::new();
            body.insert("title".into(), Value::String(title));
            for (key, value) in [
                ("source", source),
                ("url", url),
                ("quote", quote),
                ("experimentId", experiment),
            ] {
                if let Some(value) = value {
                    body.insert(key.into(), Value::String(value));
                }
            }
            let data = client
                .post(
                    &format!("/api/spaces/research/projects/{}/papers", segment(&project)),
                    Value::Object(body),
                )
                .await?;
            if json {
                return print_json(&data);
            }
            println!(
                "  {} {} {}",
                "paper".cyan(),
                data["title"].as_str().unwrap_or("-").bold(),
                data["id"].as_str().unwrap_or("-").dimmed()
            );
        }
    }
    Ok(())
}

/// The request body for a run from its flags: metrics as `name=value`, series comma separated.
fn run_body(fields: RunFieldArgs) -> Result<Value> {
    let mut body = Map::new();
    for (key, value) in [
        ("label", fields.label),
        ("backend", fields.backend),
        ("status", fields.status),
    ] {
        if let Some(value) = value {
            body.insert(key.into(), Value::String(value));
        }
    }
    if let Some(done) = fields.done {
        body.insert("sessionsDone".into(), done.into());
    }
    if let Some(total) = fields.total {
        body.insert("sessionsTotal".into(), total.into());
    }
    if !fields.metrics.is_empty() {
        let mut metrics = Map::new();
        for raw in &fields.metrics {
            let (name, value) = raw.split_once('=').ok_or_else(|| {
                AppError::Validation(format!("metric `{raw}` must be name=value"))
            })?;
            let value: f64 = value.trim().parse().map_err(|_| {
                AppError::Validation(format!("metric `{raw}` needs a number after ="))
            })?;
            metrics.insert(name.trim().to_owned(), value.into());
        }
        body.insert("metrics".into(), Value::Object(metrics));
    }
    if let Some(series) = fields.series {
        let values = series
            .split(',')
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(|v| {
                v.parse::<f64>().map_err(|_| {
                    AppError::Validation(format!("series value `{v}` is not a number"))
                })
            })
            .collect::<Result<Vec<f64>>>()?;
        body.insert("series".into(), values.into());
    }
    Ok(Value::Object(body))
}

fn with_query(path: &str, query: &[(&str, String)]) -> String {
    if query.is_empty() {
        return path.to_owned();
    }
    let mut url = reqwest::Url::parse("http://localhost").expect("static URL");
    url.query_pairs_mut()
        .extend_pairs(query.iter().map(|(k, v)| (*k, v.as_str())));
    format!("{path}?{}", url.query().unwrap_or_default())
}

fn segment(raw: &str) -> String {
    let mut url = reqwest::Url::parse("http://localhost/").expect("static URL");
    if let Ok(mut segments) = url.path_segments_mut() {
        segments.push(raw);
    }
    url.path().trim_start_matches('/').to_owned()
}

fn print_experiment(experiment: &Value) {
    let text = |key: &str| experiment[key].as_str().unwrap_or("-").to_owned();
    println!(
        "  {} {} [{}] {}",
        text("status").cyan(),
        text("title").bold(),
        text("branchName"),
        text("id").dimmed()
    );
}

fn print_run(run: &Value) {
    let text = |key: &str| run[key].as_str().unwrap_or("-").to_owned();
    println!(
        "  {} {} {} {} {}",
        text("label").bold(),
        text("backend"),
        text("status").cyan(),
        run["metrics"],
        text("id").dimmed()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(metrics: &[&str], series: Option<&str>) -> RunFieldArgs {
        RunFieldArgs {
            label: None,
            backend: Some("modal".into()),
            status: None,
            done: Some(26),
            total: Some(40),
            metrics: metrics.iter().map(|m| (*m).to_owned()).collect(),
            series: series.map(str::to_owned),
            json: false,
        }
    }

    #[test]
    fn run_body_parses_metrics_and_series() {
        let body = run_body(fields(
            &["success=75.1", "questions = 1.8"],
            Some("50, 60,75.1"),
        ))
        .unwrap();
        assert_eq!(body["backend"], "modal");
        assert_eq!(body["sessionsDone"], 26);
        assert_eq!(body["metrics"]["success"], 75.1);
        assert_eq!(body["metrics"]["questions"], 1.8);
        assert_eq!(body["series"], serde_json::json!([50.0, 60.0, 75.1]));
    }

    #[test]
    fn run_body_refuses_malformed_metrics() {
        assert!(run_body(fields(&["success"], None)).is_err());
        assert!(run_body(fields(&["success=high"], None)).is_err());
        assert!(run_body(fields(&[], Some("1,x"))).is_err());
    }
}
