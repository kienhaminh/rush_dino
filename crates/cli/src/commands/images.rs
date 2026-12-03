use std::time::Duration;

use clap::Subcommand;
use colored::Colorize;
use serde_json::json;

use rushdino_common::Result;

#[derive(clap::Args, Debug)]
pub struct ImageArgs {
    #[command(subcommand)]
    pub action: ImageAction,
}

#[derive(Subcommand, Debug)]
pub enum ImageAction {
    /// Generate one image from a text prompt and save it under documents/images
    ///
    /// Without a backend flag it tries Codex (OpenAI sign-in), then Antigravity (Google
    /// sign-in), then a Gemini API key, moving on only when one is unavailable or out of quota.
    /// Can take minutes; from an agent's bash, give the call a timeout of 200 seconds or more.
    Generate {
        #[command(flatten)]
        backend: ImageBackend,
        /// What the image shows
        #[arg(long)]
        prompt: String,
        /// File name in snake_case, no extension, e.g. hero_robot_icon
        #[arg(long)]
        name: String,
        /// 1K (default), 2K or 4K
        #[arg(long)]
        resolution: Option<String>,
        /// 1:1, 2:3, 3:2, 3:4, 4:3, 4:5, 5:4, 9:16, 16:9 or 21:9
        #[arg(long)]
        aspect_ratio: Option<String>,
        #[arg(long)]
        json: bool,
    },
}

/// Which backend `image generate` uses; none tries each in turn.
#[derive(clap::Args, Debug)]
#[group(multiple = false)]
pub struct ImageBackend {
    /// Only Codex, with the connected OpenAI sign-in
    #[arg(long)]
    codex: bool,
    /// Only Antigravity, with its Google sign-in
    #[arg(long)]
    antigravity: bool,
    /// Only Gemini, with the Gemini API key from Settings
    #[arg(long)]
    gemini: bool,
}

impl ImageBackend {
    fn provider(&self) -> &'static str {
        match (self.codex, self.antigravity, self.gemini) {
            (true, _, _) => "codex",
            (_, true, _) => "antigravity",
            (_, _, true) => "gemini",
            _ => "auto",
        }
    }
}

pub async fn run(args: ImageArgs) -> Result<()> {
    let client = super::client()?;
    match args.action {
        ImageAction::Generate {
            backend,
            prompt,
            name,
            resolution,
            aspect_ratio,
            json,
        } => {
            let data = client
                .post_with_timeout(
                    "/api/images",
                    json!({
                        "provider": backend.provider(),
                        "prompt": prompt,
                        "name": name,
                        "resolution": resolution,
                        "aspectRatio": aspect_ratio,
                    }),
                    Duration::from_secs(300),
                )
                .await?;
            if json {
                return super::print_json(&data);
            }
            println!(
                "{} Image saved: {} ({})",
                "✔".green(),
                data["path"].as_str().unwrap_or("-").bold(),
                data["provider"].as_str().unwrap_or("-")
            );
            for note in data["notes"].as_array().cloned().unwrap_or_default() {
                println!("  {}", note.as_str().unwrap_or_default());
            }
            let fallback: Vec<&str> = data["fallback"]
                .as_array()
                .map(|reasons| reasons.iter().filter_map(|r| r.as_str()).collect())
                .unwrap_or_default();
            if !fallback.is_empty() {
                println!("  {} {}", "skipped:".dimmed(), fallback.join("; ").dimmed());
            }
        }
    }
    Ok(())
}
