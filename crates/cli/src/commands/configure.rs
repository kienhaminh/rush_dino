use std::io::{BufRead, IsTerminal};

use colored::Colorize;
use dialoguer::{theme::ColorfulTheme, Input, Password, Select};

use rushdino_common::{
    config::{AuthMethod, ChatModelChoice, ModelSelection, NewProfile, Provider},
    init, AppConfig, AppError, CredentialsConfig, Result,
};

#[derive(clap::Args, Debug)]
pub struct ConfigureArgs {
    /// Add a provider profile: ollama, openai, anthropic, openrouter or opencode
    #[arg(long, value_parser = parse_provider)]
    pub provider: Option<Provider>,

    /// The profile's default model
    #[arg(long, requires = "provider")]
    pub model: Option<String>,

    /// The profile's base URL (Ollama, OpenRouter, OpenCode, Vercel)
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

    /// auto: Jev picks the model and effort of each message (needs a TypeSafe key);
    /// manual: runs use the model picked in Main chat
    #[arg(long, value_parser = parse_selection)]
    pub model_selection: Option<ModelSelection>,
}

fn parse_selection(value: &str) -> std::result::Result<ModelSelection, String> {
    match value.to_ascii_lowercase().as_str() {
        "auto" => Ok(ModelSelection::Auto),
        "manual" => Ok(ModelSelection::Manual),
        other => Err(format!(
            "unknown model selection {other:?}; use auto or manual"
        )),
    }
}

fn parse_provider(value: &str) -> std::result::Result<Provider, String> {
    match value.to_ascii_lowercase().as_str() {
        "ollama" => Ok(Provider::Ollama),
        "openai" => Ok(Provider::OpenAI),
        "anthropic" => Ok(Provider::Anthropic),
        "openrouter" => Ok(Provider::OpenRouter),
        "opencode" => Ok(Provider::OpenCode),
        "vercel" => Ok(Provider::Vercel),
        other => Err(format!(
            "unknown provider {other:?}; use ollama, openai, anthropic, openrouter, opencode or vercel"
        )),
    }
}

pub async fn run(args: ConfigureArgs) -> Result<()> {
    let home = init::ensure_rushdino_dir()?;
    let config_path = home.join("config.toml");
    let credentials_path = home.join("credentials.toml");
    let mut credentials = CredentialsConfig::load_from_path(&credentials_path)?;

    let keys = [
        (&args.openai_key, &mut credentials.openai_api_key),
        (&args.anthropic_key, &mut credentials.anthropic_api_key),
        (&args.brave_api_key, &mut credentials.brave_api_key),
        (&args.gemini_key, &mut credentials.gemini_api_key),
        (&args.typesafe_key, &mut credentials.typesafe_api_key),
    ];
    let mut saved_keys = false;
    for (value, slot) in keys {
        if let Some(value) = value {
            *slot = Some(value.trim().to_owned());
            saved_keys = true;
        }
    }

    let interactive = args.provider.is_none() && !saved_keys && args.model_selection.is_none();
    if interactive && !std::io::stdin().is_terminal() {
        return Err(AppError::Validation(
            "nothing to configure; pass --provider or a key flag (see `rushdino configure --help`)"
                .to_owned(),
        ));
    }

    let mut config = AppConfig::load_from_path(&config_path)?;
    let request = if interactive {
        Some(ask_profile(&config)?)
    } else {
        args.provider
            .clone()
            .map(|kind| profile_from_flags(&args, kind, &config))
            .transpose()?
    };

    if let Some(request) = request {
        request.validate()?;
        let profile = request.add_to(
            uuid::Uuid::new_v4().to_string(),
            &mut config,
            &mut credentials,
        );
        if config.chat_model_choice.is_none() {
            config.chat_model_choice = Some(ChatModelChoice {
                profile_id: profile.id.clone(),
                model: None,
            });
        }
        println!(
            "{} Added provider profile {} ({}, {})",
            "✔".green(),
            profile.name.bold(),
            profile.id,
            profile.default_model
        );
    }
    let selection = if interactive {
        Some(ask_selection(&config)?)
    } else {
        args.model_selection
    };
    if let Some(selection) = selection {
        if selection == ModelSelection::Auto
            && !credentials.clone().with_env_fallbacks().has_typesafe_key()
        {
            if !std::io::stdin().is_terminal() {
                return Err(AppError::Validation(
                    "auto model selection needs a TypeSafe API key; pass --typesafe-key".to_owned(),
                ));
            }
            credentials.typesafe_api_key = Some(prompt_typesafe_key()?);
            saved_keys = true;
        }
        config.agent.model_selection = selection;
    }
    config.save_to_path(&config_path)?;
    credentials.save_to_path(&credentials_path)?;
    if saved_keys {
        println!("{} Credentials saved.", "✔".green());
    }
    println!(
        "{} Model selection: {}",
        "✔".green(),
        selection_summary(&config, &credentials.with_env_fallbacks())
    );
    if crate::service::detect().is_ok_and(|manager| manager.is_running()) {
        println!(
            "{} Run {} for the change to take effect.",
            "i".yellow(),
            "rushdino restart".yellow()
        );
    }
    Ok(())
}

fn default_model(kind: &Provider, config: &AppConfig) -> Option<String> {
    match kind {
        Provider::Ollama => Some(config.ollama.model.clone()),
        Provider::OpenAI => Some(config.openai.model.clone()),
        Provider::Anthropic => Some(config.anthropic.model.clone()),
        Provider::OpenRouter | Provider::OpenCode | Provider::Vercel => None,
    }
}

fn display_name(kind: &Provider) -> &'static str {
    match kind {
        Provider::Ollama => "Ollama",
        Provider::OpenAI => "OpenAI",
        Provider::Anthropic => "Anthropic",
        Provider::OpenRouter => "OpenRouter",
        Provider::OpenCode => "OpenCode",
        Provider::Vercel => "Vercel AI Gateway",
    }
}

fn profile_from_flags(
    args: &ConfigureArgs,
    kind: Provider,
    config: &AppConfig,
) -> Result<NewProfile> {
    let default_model = args
        .model
        .clone()
        .or_else(|| default_model(&kind, config))
        .ok_or_else(|| AppError::Validation(format!("{kind:?} needs --model")))?;
    let api_key = if kind == Provider::Ollama {
        None
    } else if args.api_key_stdin {
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        Some(line.trim().to_owned())
    } else {
        let given = match kind {
            Provider::OpenAI => args.openai_key.clone(),
            Provider::Anthropic => args.anthropic_key.clone(),
            _ => None,
        };
        match given {
            Some(key) => Some(key),
            None if std::io::stdin().is_terminal() => Some(prompt_key(&kind)?),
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
        default_model,
        args.base_url.clone(),
        api_key,
        config,
    ))
}

fn new_profile(
    kind: Provider,
    name: Option<String>,
    default_model: String,
    base_url: Option<String>,
    api_key: Option<String>,
    config: &AppConfig,
) -> NewProfile {
    let (auth_method, base_url) = if kind == Provider::Ollama {
        (
            AuthMethod::None,
            base_url.or_else(|| Some(config.ollama.base_url.clone())),
        )
    } else {
        (AuthMethod::ApiKey, base_url)
    };
    NewProfile {
        name: name.unwrap_or_else(|| display_name(&kind).to_owned()),
        provider_kind: kind,
        auth_method,
        default_model,
        base_url,
        api_key,
    }
}

fn prompt_key(kind: &Provider) -> Result<String> {
    Password::with_theme(&ColorfulTheme::default())
        .with_prompt(format!("{} API key", display_name(kind)))
        .interact()
        .map_err(|e| AppError::Validation(format!("could not read the API key: {e}")))
}

fn ask_profile(config: &AppConfig) -> Result<NewProfile> {
    let theme = ColorfulTheme::default();
    let kinds = [
        Provider::Anthropic,
        Provider::OpenAI,
        Provider::OpenRouter,
        Provider::OpenCode,
        Provider::Vercel,
        Provider::Ollama,
    ];
    let labels: Vec<_> = kinds.iter().map(display_name).collect();
    let choice = Select::with_theme(&theme)
        .with_prompt("Provider")
        .items(&labels)
        .default(0)
        .interact()
        .map_err(|e| AppError::Validation(format!("could not read the provider: {e}")))?;
    let kind = kinds[choice].clone();
    let mut model = Input::<String>::with_theme(&theme).with_prompt("Default model");
    if let Some(default) = default_model(&kind, config) {
        model = model.default(default);
    }
    let model = model
        .interact_text()
        .map_err(|e| AppError::Validation(format!("could not read the model: {e}")))?;
    let (base_url, api_key) = if kind == Provider::Ollama {
        let url = Input::<String>::with_theme(&theme)
            .with_prompt("Ollama base URL")
            .default(config.ollama.base_url.clone())
            .interact_text()
            .map_err(|e| AppError::Validation(format!("could not read the URL: {e}")))?;
        (Some(url), None)
    } else {
        (None, Some(prompt_key(&kind)?))
    };
    Ok(new_profile(kind, None, model, base_url, api_key, config))
}

fn prompt_typesafe_key() -> Result<String> {
    let key = Password::with_theme(&ColorfulTheme::default())
        .with_prompt("TypeSafe API key (Jev)")
        .interact()
        .map_err(|e| AppError::Validation(format!("could not read the API key: {e}")))?;
    Ok(key.trim().to_owned())
}

fn ask_selection(config: &AppConfig) -> Result<ModelSelection> {
    let choices = [ModelSelection::Manual, ModelSelection::Auto];
    let labels = [
        "Manual: use the model picked in Main chat",
        "Auto: Jev picks the model of each message (needs a TypeSafe API key)",
    ];
    let current = usize::from(config.agent.model_selection == ModelSelection::Auto);
    let choice = Select::with_theme(&ColorfulTheme::default())
        .with_prompt("Model selection")
        .items(&labels)
        .default(current)
        .interact()
        .map_err(|e| AppError::Validation(format!("could not read the selection: {e}")))?;
    Ok(choices[choice])
}

/// How runs pick their model, e.g. `manual, Main chat model: Ollama / qwen3:8b`.
pub fn selection_summary(config: &AppConfig, credentials: &CredentialsConfig) -> String {
    let mode = match (
        config.agent.model_selection,
        config.effective_model_selection(credentials),
    ) {
        (_, ModelSelection::Auto) => "auto (Jev)",
        (ModelSelection::Auto, ModelSelection::Manual) => "manual (auto needs a TypeSafe key)",
        (ModelSelection::Manual, ModelSelection::Manual) => "manual",
    };
    let chat = config.chat_model_choice.as_ref().and_then(|choice| {
        let profile = config.profiles.iter().find(|p| p.id == choice.profile_id)?;
        let model = config
            .chat_model_for(&profile.id)
            .unwrap_or(&profile.default_model);
        Some(format!("{} / {model}", profile.name))
    });
    match chat {
        Some(chat) => format!("{mode}, Main chat model: {chat}"),
        None => mode.to_owned(),
    }
}
