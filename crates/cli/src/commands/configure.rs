use std::io::{BufRead, IsTerminal};

use colored::Colorize;
use dialoguer::{theme::ColorfulTheme, Input, Password, Select};

use rushdino_common::{
    config::{AuthMethod, ChatModelChoice, NewProfile, Provider},
    init, AppConfig, AppError, CredentialsConfig, Result,
};

#[derive(clap::Args, Debug)]
pub struct ConfigureArgs {
    /// Add a provider profile: openrouter, opencode or vercel. OpenAI and Anthropic connect by
    /// signing in from Settings › Providers in the desktop app.
    #[arg(long, value_parser = parse_provider)]
    pub provider: Option<Provider>,

    /// The model Main chat runs on the new profile
    #[arg(long, requires = "provider")]
    pub model: Option<String>,

    /// The profile's base URL (OpenRouter, OpenCode, Vercel)
    #[arg(long, requires = "provider")]
    pub base_url: Option<String>,

    /// The profile's display name
    #[arg(long, requires = "provider")]
    pub name: Option<String>,

    /// Read the profile's API key from the first line of stdin
    #[arg(long, requires = "provider")]
    pub api_key_stdin: bool,

    /// TinyFish API key for web search (non-interactive)
    #[arg(long, alias = "tinyfish-key")]
    pub tinyfish_api_key: Option<String>,

    /// Google Gemini API key (non-interactive)
    #[arg(long, alias = "gemini-api-key")]
    pub gemini_key: Option<String>,

    /// TypeSafe API key for Jev
    #[arg(long, alias = "typesafe-api-key")]
    pub typesafe_key: Option<String>,
}

fn parse_provider(value: &str) -> std::result::Result<Provider, String> {
    match value.to_ascii_lowercase().as_str() {
        "openai" => Ok(Provider::OpenAI),
        "anthropic" => Ok(Provider::Anthropic),
        "antigravity" => Ok(Provider::Antigravity),
        "openrouter" => Ok(Provider::OpenRouter),
        "opencode" => Ok(Provider::OpenCode),
        "vercel" => Ok(Provider::Vercel),
        other => Err(format!(
            "unknown provider {other:?}; use openrouter, opencode or vercel"
        )),
    }
}

pub async fn run(args: ConfigureArgs) -> Result<()> {
    let home = init::ensure_rushdino_dir()?;
    let config_path = home.join("config.toml");
    let credentials_path = home.join("credentials.toml");
    if let Some(kind) = &args.provider {
        // OpenAI and Anthropic refuse an API key before one is read.
        kind.check_connection(&AuthMethod::ApiKey)
            .map_err(AppError::Validation)?;
    }
    let saved_keys = [&args.tinyfish_api_key, &args.gemini_key, &args.typesafe_key]
        .iter()
        .any(|key| key.is_some());

    let interactive = args.provider.is_none() && !saved_keys;
    if interactive && !std::io::stdin().is_terminal() {
        return Err(AppError::Validation(
            "nothing to configure; pass --provider or a key flag (see `rushdino configure --help`)"
                .to_owned(),
        ));
    }

    let request = if interactive {
        Some(ask_profile()?)
    } else {
        args.provider
            .clone()
            .map(|kind| profile_from_flags(&args, kind))
            .transpose()?
            .map(|request| (request, args.model.clone()))
    };

    let _lock = rushdino_common::config::lock_config(&config_path)?;
    let mut config = AppConfig::load_from_path(&config_path)?;
    let mut credentials = CredentialsConfig::load_from_path(&credentials_path)?;
    for (value, slot) in [
        (&args.tinyfish_api_key, &mut credentials.tinyfish_api_key),
        (&args.gemini_key, &mut credentials.gemini_api_key),
        (&args.typesafe_key, &mut credentials.typesafe_api_key),
    ] {
        if let Some(value) = value {
            *slot = Some(value.trim().to_owned());
        }
    }
    if let Some((request, model)) = request {
        request.validate()?;
        let profile = request.add_to(
            uuid::Uuid::new_v4().to_string(),
            &mut config,
            &mut credentials,
        );
        println!(
            "{} Added provider profile {} ({})",
            "✔".green(),
            profile.name.bold(),
            profile.id,
        );
        match model
            .map(|model| model.trim().to_owned())
            .filter(|model| !model.is_empty())
        {
            Some(model) => {
                config.chat_model_choice = Some(ChatModelChoice {
                    profile_id: profile.id.clone(),
                    model,
                })
            }
            None if config.chat_model_choice.is_none() => println!(
                "{} Pass {} before chatting with this profile.",
                "i".yellow(),
                "--model".yellow()
            ),
            None => {}
        }
    }
    config.save_to_path(&config_path)?;
    credentials.save_to_path(&credentials_path)?;
    drop(_lock);
    if saved_keys {
        println!("{} Credentials saved.", "✔".green());
    }
    match reload_running_server().await {
        Reload::Done { chat_ready: true } => {
            println!("{} The running server uses it now.", "✔".green());
        }
        Reload::Done { chat_ready: false } => {
            println!("{} The running server uses it now.", "✔".green());
            println!(
                "{} Chat still needs a sign-in: connect OpenAI or Anthropic in RushDino Desktop \
                 (Settings › Providers), or sign in to a coding CLI such as Claude Code or Codex.",
                "i".yellow()
            );
        }
        Reload::NotRunning => {}
        Reload::Failed => println!(
            "{} Run {} for the change to take effect.",
            "i".yellow(),
            "rushdino restart".yellow()
        ),
    }
    Ok(())
}

enum Reload {
    Done {
        chat_ready: bool,
    },
    /// No server answers on this home's address; it reads the files when it starts.
    NotRunning,
    Failed,
}

/// Asks the server running on this home to read the saved files again, so the change works
/// without a restart.
async fn reload_running_server() -> Reload {
    let Ok(client) = crate::api_client::ApiClient::try_new() else {
        return Reload::Failed;
    };
    if client
        .get_with_timeout("/healthz", std::time::Duration::from_secs(2))
        .await
        .is_err()
    {
        return if crate::service::detect().is_ok_and(|manager| manager.is_running()) {
            Reload::Failed
        } else {
            Reload::NotRunning
        };
    }
    match client
        .post("/api/config/reload", serde_json::json!({}))
        .await
    {
        Ok(reply) => Reload::Done {
            chat_ready: reply["chatReady"].as_bool().unwrap_or(false),
        },
        Err(_) => Reload::Failed,
    }
}

fn profile_from_flags(args: &ConfigureArgs, kind: Provider) -> Result<NewProfile> {
    let api_key = if args.api_key_stdin {
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        line.trim().to_owned()
    } else if std::io::stdin().is_terminal() {
        prompt_key(&kind)?
    } else {
        return Err(AppError::Validation(
            "pass the API key with --api-key-stdin".to_owned(),
        ));
    };
    Ok(new_profile(
        kind,
        args.name.clone(),
        args.base_url.clone(),
        api_key,
    ))
}

fn new_profile(
    kind: Provider,
    name: Option<String>,
    base_url: Option<String>,
    api_key: String,
) -> NewProfile {
    NewProfile {
        name: name.unwrap_or_else(|| kind.display_name().to_owned()),
        provider_kind: kind,
        auth_method: AuthMethod::ApiKey,
        base_url,
        api_key: Some(api_key),
    }
}

fn prompt_key(kind: &Provider) -> Result<String> {
    Password::with_theme(&ColorfulTheme::default())
        .with_prompt(format!("{} API key", kind.display_name()))
        .interact()
        .map_err(|e| AppError::Validation(format!("could not read the API key: {e}")))
}

/// A profile to add and, when given, the model Main chat runs on it.
fn ask_profile() -> Result<(NewProfile, Option<String>)> {
    let theme = ColorfulTheme::default();
    // OpenAI and Anthropic connect by signing in from the desktop app.
    let kinds = [Provider::OpenRouter, Provider::OpenCode, Provider::Vercel];
    let labels: Vec<_> = kinds.iter().map(Provider::display_name).collect();
    let choice = Select::with_theme(&theme)
        .with_prompt("Provider")
        .items(&labels)
        .default(0)
        .interact()
        .map_err(|e| AppError::Validation(format!("could not read the provider: {e}")))?;
    let kind = kinds[choice].clone();
    let model = Input::<String>::with_theme(&theme)
        .with_prompt("Chat model (leave empty to choose in Main chat)")
        .allow_empty(true)
        .interact_text()
        .map_err(|e| AppError::Validation(format!("could not read the model: {e}")))?;
    let api_key = prompt_key(&kind)?;
    Ok((new_profile(kind, None, None, api_key), Some(model)))
}
