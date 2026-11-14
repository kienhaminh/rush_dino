use clap::Subcommand;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use super::{client, print_json};

#[derive(clap::Args, Debug)]
pub struct SkillProposalArgs {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand, Debug)]
enum Action {
    /// List proposals and their evidence
    List {
        #[arg(long)]
        json: bool,
    },
    /// Record review of a proposal; this does not apply its changes
    Acknowledge {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Dismiss a proposal without changing the skill
    Dismiss {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: SkillProposalArgs) -> Result<()> {
    let client = client()?;
    match args.action {
        Action::List { json } => {
            let data = client.get("/api/dreams/skill-proposals").await?;
            if json {
                return print_json(&data);
            }
            println!(
                "Acknowledgement records review only; it does not apply changes to the skill."
            );
            let proposals = data["proposals"].as_array().ok_or_else(|| {
                AppError::Agent("server response is missing skill proposals".into())
            })?;
            if proposals.is_empty() {
                println!("No skill proposals.");
            }
            for proposal in proposals {
                print_proposal(proposal);
            }
        }
        Action::Acknowledge { id, json } => decide(&client, &id, "acknowledged", json).await?,
        Action::Dismiss { id, json } => decide(&client, &id, "dismissed", json).await?,
    }
    Ok(())
}

async fn decide(
    client: &crate::api_client::ApiClient,
    id: &str,
    decision: &str,
    json: bool,
) -> Result<()> {
    let mut url = reqwest::Url::parse("http://localhost/").expect("valid URL");
    url.path_segments_mut().expect("base URL").push(id);
    let id = url.path().trim_start_matches('/');
    let data = client
        .post(
            &format!("/api/dreams/skill-proposals/{id}/decision"),
            json!({"decision": decision}),
        )
        .await?;
    if json {
        return print_json(&data);
    }
    println!("Proposal {id}: {decision}. No skill changes were applied.");
    Ok(())
}

fn print_proposal(proposal: &Value) {
    let field = |key: &str| proposal[key].as_str().unwrap_or("-");
    println!("\n{}  {}  {}", field("id"), field("skill"), field("status"));
    println!("Base hash: {}", field("baseHash"));
    println!("Rationale: {}", field("rationale"));
    println!("Diff:\n{}", field("diff"));
    println!("Evidence:");
    for id in proposal["evidence"].as_array().into_iter().flatten() {
        let id = id.as_str().unwrap_or("-");
        let observation = proposal["observations"]
            .as_array()
            .and_then(|observations| {
                observations
                    .iter()
                    .find(|observation| observation["id"] == id)
            });
        if let Some(observation) = observation {
            println!(
                "  {} [{}] {}",
                id,
                observation["provenance"].as_str().unwrap_or("-"),
                observation["content"].as_str().unwrap_or("")
            );
            println!("    Source: {}", observation["evidence"]);
        } else {
            println!("  {id} (source unavailable)");
        }
    }
}
