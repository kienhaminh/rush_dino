use std::io::{BufRead, IsTerminal};

use colored::Colorize;
use dialoguer::{theme::ColorfulTheme, Input, Password, Select};

use rushdino_common::{
    config::{AuthMethod, ChatModelChoice, NewProfile, Provider},
    init, AppConfig, AppError, CredentialsConfig, Result,
};

#[derive(clap::Args, Debug)]
pub struct ConfigureArgs {
    /// Add a provider profile: openai, anthropic, openrouter, opencode or vercel
    #[arg(long, value_parser = parse_provider)]
    pub provider: Option<Provider>,

    /// The model Main chat runs on the new profile
    #[arg(long, requires = "provider")]
    pub model: Option<String>,

    /// The profile's base URL (OpenAI, Anthropic, OpenRouter, OpenCode, Vercel)
    #[arg(long, requires = "provider")]
    pub base_url: Option<String>,

    /// The profile's display name
    #[arg(long, requires = "provider")]
    pub name: Option<String>,

    /// Read the profile's API key from the first line of stdin
    #[arg(long, requires = "provider")]
    pub api_key_stdin: bool,

    /// OpenAI API key (non-interactive)
    #[arg(long)]
    pub openai_key: Option<String>,

    /// Anthropic API key (non-interactive)
    #[arg(long)]
    pub anthropic_key: Option<String>,

    /// Brave Search API key (non-interactive)
    #[arg(long)]
    pub brave_api_key: Option<String>,

    /// Google Gemini API key (non-interactive)
    #[arg(long)]
    pub gemini_key: Option<String>,

    /// TypeSafe API key for Jev
    #[arg(long)]
    pub typesafe_key: Option<String>,
}

fn parse_provider(value: &str) -> std::result::Result<Provider, String> {
    match value.to_ascii_lowercase().as_str() {
        "openai" => Ok(Provider::OpenAI),
        "anthropic" => Ok(Provider::Anthropic),
        "openrouter" => Ok(Provider::OpenRouter),
        "opencode" => Ok(Provider::OpenCode),
        "vercel" => Ok(Provider::Vercel),
        other => Err(format!(
            "unknown provider {other:?}; use openai, anthropic, openrouter, opencode or vercel"
        )),
    }
}

pub async fn run(args: ConfigureArgs) -> Result<()> {
    let home = init::ensure_rushdino_dir()?;
    let config_path = home.join("config.toml");
    let credentials_path = home.join("credentials.toml");
    let saved_keys = [
        &args.openai_key,
        &args.anthropic_key,
        &args.brave_api_key,
        &args.gemini_key,
        &args.typesafe_key,
    ]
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
        (&args.openai_key, &mut credentials.openai_api_key),
        (&args.anthropic_key, &mut credentials.anthropic_api_key),
        (&args.brave_api_key, &mut credentials.brave_api_key),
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
    if crate::service::detect().is_ok_and(|manager| manager.is_running()) {
        println!(
            "{} Run {} for the change to take effect.",
            "i".yellow(),
            "rushdino restart".yellow()
        );
    }
    Ok(())
}

fn display_name(kind: &Provider) -> &'static str {
    match kind {
        Provider::OpenAI => "OpenAI",
        Provider::Anthropic => "Anthropic",
        Provider::OpenRouter => "OpenRouter",
        Provider::OpenCode => "OpenCode",
        Provider::Vercel => "Vercel AI Gateway",
    }
}

fn profile_from_flags(args: &ConfigureArgs, kind: Provider) -> Result<NewProfile> {
    let api_key = if args.api_key_stdin {
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        line.trim().to_owned()
    } else {
        let given = match kind {
            Provider::OpenAI => args.openai_key.clone(),
            Provider::Anthropic => args.anthropic_key.clone(),
            _ => None,
        };
        match given {
            Some(key) => key,
            None if std::io::stdin().is_terminal() => prompt_key(&kind)?,
            None => {
                return Err(AppError::Validation(
                    "pass the API key with --api-key-stdin".to_owned(),
                ))
            }
        }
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
        name: name.unwrap_or_else(|| display_name(&kind).to_owned()),
        provider_kind: kind,
        auth_method: AuthMethod::ApiKey,
        base_url,
        api_key: Some(api_key),
    }
}

fn prompt_key(kind: &Provider) -> Result<String> {
    Password::with_theme(&ColorfulTheme::default())
        .with_prompt(format!("{} API key", display_name(kind)))
        .interact()
        .map_err(|e| AppError::Validation(format!("could not read the API key: {e}")))
}

/// A profile to add and, when given, the model Main chat runs on it.
fn ask_profile() -> Result<(NewProfile, Option<String>)> {
    let theme = ColorfulTheme::default();
    let kinds = [
        Provider::Anthropic,
        Provider::OpenAI,
        Provider::OpenRouter,
        Provider::OpenCode,
        Provider::Vercel,
    ];
    let labels: Vec<_> = kinds.iter().map(display_name).collect();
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
