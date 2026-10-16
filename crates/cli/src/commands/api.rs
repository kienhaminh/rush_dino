use std::io::Read;

use clap::Subcommand;
use reqwest::Method;
use rushdino_common::{AppError, Result};
use rushdino_security::api_danger;
use rushdino_server::api_routes;
use serde_json::{json, Value};

use crate::api_client::ApiClient;

const REFUSED: i32 = 2;

#[derive(clap::Args, Debug)]
#[command(
    args_conflicts_with_subcommands = true,
    subcommand_negates_reqs = true,
    disable_help_subcommand = true
)]
pub struct ApiArgs {
    #[command(subcommand)]
    pub list: Option<ApiList>,
    /// GET, POST, PUT, PATCH or DELETE
    #[arg(required = true)]
    pub method: Option<String>,
    /// A path under /api/, with any query string
    #[arg(required = true)]
    pub path: Option<String>,
    /// JSON request body
    #[arg(long, conflicts_with = "data_stdin")]
    pub data: Option<String>,
    /// Read the JSON request body from stdin
    #[arg(long)]
    pub data_stdin: bool,
    /// Send a call that changes credentials, deletes data or releases the kill switch
    #[arg(long)]
    pub yes: bool,
    /// Print `{"status": <code>, "body": <response>}` instead of the raw body
    #[arg(long)]
    pub json: bool,
}

#[derive(Subcommand, Debug)]
pub enum ApiList {
    /// List the server's routes with their purpose and whether they need --yes
    Routes {
        /// Print the catalog as a JSON array
        #[arg(long)]
        json: bool,
    },
}

pub async fn run(args: ApiArgs) -> Result<()> {
    if let Some(ApiList::Routes { json }) = args.list {
        print_routes(json);
        return Ok(());
    }
    let (Some(method), Some(path)) = (args.method, args.path) else {
        return Err(AppError::Validation("METHOD and PATH are required".into()));
    };
    let method = parse_method(&method)?;
    check_path(&path)?;
    let body = match (args.data, args.data_stdin) {
        (Some(data), _) => Some(data),
        (None, true) => {
            let mut data = String::new();
            std::io::stdin().read_to_string(&mut data)?;
            Some(data)
        }
        (None, false) => None,
    };
    if let Some(body) = &body {
        serde_json::from_str::<Value>(body)
            .map_err(|e| AppError::Validation(format!("request body is not JSON: {e}")))?;
    }
    if let Some(reason) = api_danger::dangerous(
        method.as_str(),
        &path,
        Some(body.as_deref().unwrap_or_default()),
    ) {
        if !args.yes {
            let message = format!(
                "refused: {method} {path} {reason}; rerun with --yes only if the user asked for it"
            );
            if args.json {
                eprintln!("{}", json!({ "refused": reason, "message": message }));
            } else {
                eprintln!("rushdino: {message}");
            }
            std::process::exit(REFUSED);
        }
    }
    let client = ApiClient::try_new()?;
    let (status, text) = client
        .send(method, &path, body.map(String::into_bytes))
        .await?;
    let ok = (200..400).contains(&status);
    let output = if args.json {
        let body = serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text));
        json!({ "status": status, "body": body }).to_string()
    } else {
        text
    };
    if ok {
        println!("{output}");
        Ok(())
    } else {
        eprintln!("{output}");
        std::process::exit(1);
    }
}

fn parse_method(method: &str) -> Result<Method> {
    let upper = method.to_ascii_uppercase();
    match upper.as_str() {
        "GET" | "POST" | "PUT" | "PATCH" | "DELETE" => Ok(upper.parse().expect("valid method")),
        _ => Err(AppError::Validation(format!(
            "unsupported method {method}; use GET, POST, PUT, PATCH or DELETE"
        ))),
    }
}

fn check_path(path: &str) -> Result<()> {
    let route = path.split('?').next().unwrap_or_default();
    let dotted = route.split('/').any(|segment| {
        let segment = segment.to_ascii_lowercase().replace("%2e", ".");
        segment == "." || segment == ".."
    });
    if !path.starts_with("/api/") || dotted || path.contains(['\\', '#']) {
        return Err(AppError::Validation(format!(
            "path must be under /api/ without dot segments: {path}"
        )));
    }
    Ok(())
}

fn print_routes(json: bool) {
    let catalog = api_routes::catalog();
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&catalog).expect("catalog serializes")
        );
        return;
    }
    let width = catalog.iter().map(|r| r.path.len()).max().unwrap_or(0);
    for route in catalog {
        let danger = route
            .danger
            .map(|reason| format!("  [--yes: {reason}]"))
            .unwrap_or_default();
        println!(
            "{:<6} {:<width$}  {}{danger}",
            route.method, route.path, route.purpose
        );
    }
}
