use clap::{Args, Subcommand};
use colored::Colorize;
use rushdino_common::Result;
use serde_json::json;

#[derive(Args, Debug)]
pub struct PairArgs {
    #[command(subcommand)]
    pub action: PairCommand,
}

#[derive(Subcommand, Debug)]
pub enum PairCommand {
    /// List pending desktop pairing requests
    List {
        /// Output raw JSON
        #[arg(long)]
        json: bool,
    },
    /// Approve a pending pairing verification code shown in RushDino Desktop
    Approve {
        /// Verification code shown in RushDino Desktop (for example, K7M-9P2)
        code: String,
        /// Output raw JSON
        #[arg(long)]
        json: bool,
    },
    /// Deny a pending pairing verification code
    Deny {
        /// Verification code to reject
        code: String,
        /// Output raw JSON
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: PairArgs) -> Result<()> {
    let client = super::client()?;
    match args.action {
        PairCommand::List { json: raw } => {
            let value = client.get("/api/pair/requests").await?;
            if raw {
                return super::print_json(&value);
            }
            let requests = value["requests"].as_array();
            match requests {
                Some(items) if !items.is_empty() => {
                    println!("{}", "Pending desktop pairing requests:".bold());
                    for item in items {
                        let code = item["code"].as_str().unwrap_or("-");
                        let device = item["deviceName"].as_str().unwrap_or("unknown");
                        let expires = item["expiresInSecs"].as_u64().unwrap_or(0);
                        println!(
                            "  {}  {}  (expires in {}s)",
                            code.yellow().bold(),
                            device,
                            expires
                        );
                    }
                }
                _ => println!("No pending desktop pairing requests."),
            }
        }
        PairCommand::Approve { code, json: raw } => {
            let value = client
                .post("/api/pair/approve", json!({ "code": code }))
                .await?;
            if raw {
                return super::print_json(&value);
            }
            let device = value["deviceName"].as_str().unwrap_or("device");
            let code = value["code"].as_str().unwrap_or("-");
            println!(
                "{} Approved pairing request {} for {}",
                "✔".green(),
                code.bold(),
                device.bold()
            );
        }
        PairCommand::Deny { code, json: raw } => {
            let value = client
                .post("/api/pair/deny", json!({ "code": code }))
                .await?;
            if raw {
                return super::print_json(&value);
            }
            let device = value["deviceName"].as_str().unwrap_or("device");
            let code = value["code"].as_str().unwrap_or("-");
            println!(
                "{} Denied pairing request {} for {}",
                "✔".green(),
                code.bold(),
                device.bold()
            );
        }
    }
    Ok(())
}
