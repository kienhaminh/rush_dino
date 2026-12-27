//! GitHub account and device login shared with GitHub's MCP connector.

pub(crate) mod account;
mod client;
pub(crate) mod login;

use std::{
    sync::{Arc, RwLock},
    time::Duration,
};

use rushdino_common::{AppError, Result};

pub(crate) use client::GithubApi;

use crate::config_store::ConfigStore;

/// Why a connector that uses the machine's GitHub account cannot connect.
pub(crate) const SIGN_IN_TO_GITHUB: &str = "sign in to GitHub on the server's machine to use it";

pub(crate) struct GithubService {
    accounts: Arc<account::Accounts>,
    http: RwLock<reqwest::Client>,
    base: RwLock<String>,
    login: login::DeviceLogin,
    /// The last token's account name, so each look at the account need not ask GitHub.
    known_login: tokio::sync::Mutex<Option<(String, String)>>,
}

/// The GitHub account this server acts as, for Settings and the sign-in dialog.
#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct AccountView {
    pub signed_in: bool,
    /// The account's GitHub name, once GitHub confirmed it.
    pub login: Option<String>,
    pub source: Option<account::TokenSource>,
    /// Whether the server can run the GitHub CLI, which signing in needs.
    pub cli: bool,
    /// The sign-in started from RushDino, if one was.
    pub sign_in: Option<login::SignIn>,
    /// Why GitHub could not be asked about the account.
    pub error: Option<String>,
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("RushDino")
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap_or_default()
}

/// The operator-facing words of an error, without the kind prefix `Display` adds.
pub(crate) fn plain(error: &AppError) -> String {
    match error {
        AppError::Provider(message)
        | AppError::NotFound(message)
        | AppError::Conflict(message)
        | AppError::Validation(message)
        | AppError::Refused { message, .. } => message.clone(),
        other => other.to_string(),
    }
}

impl GithubService {
    pub(crate) fn new(store: Arc<ConfigStore>) -> Self {
        Self {
            accounts: Arc::new(account::Accounts::new(store)),
            http: RwLock::new(http_client()),
            base: RwLock::new(client::API.to_owned()),
            login: login::DeviceLogin::default(),
            known_login: tokio::sync::Mutex::new(None),
        }
    }

    /// Where the account's token comes from, shared with GitHub's MCP connector.
    pub(crate) fn accounts(&self) -> Arc<account::Accounts> {
        Arc::clone(&self.accounts)
    }

    /// The account this server acts as, and any sign-in under way.
    pub(crate) async fn account(&self) -> AccountView {
        let mut view = AccountView {
            signed_in: false,
            login: None,
            source: None,
            cli: self.accounts.gh_program().is_some(),
            sign_in: self.login.state(),
            error: None,
        };
        let Some(api) = self.api().await else {
            return view;
        };
        view.source = Some(api.token.source);
        let known = self.known_login.lock().await.clone();
        if let Some((_, login)) = known.filter(|(token, _)| *token == api.token.value) {
            view.signed_in = true;
            view.login = Some(login);
            return view;
        }
        match api.rest(reqwest::Method::GET, "/user", None).await {
            Ok(user) => {
                view.signed_in = true;
                view.login = user["login"].as_str().map(str::to_owned);
                if let Some(login) = &view.login {
                    *self.known_login.lock().await = Some((api.token.value.clone(), login.clone()));
                }
            }
            Err(AppError::Refused {
                code: "github_signed_out",
                ..
            }) => view.source = None,
            Err(error) => {
                view.signed_in = true;
                view.error = Some(plain(&error));
            }
        }
        view
    }

    /// Starts signing this machine in to GitHub with its CLI; `on_signed_in` runs once GitHub
    /// approved. Signed in already, it says so and starts nothing.
    pub(crate) async fn sign_in(&self, on_signed_in: login::OnSignedIn) -> Result<login::SignIn> {
        if self.account().await.signed_in {
            return Ok(login::SignIn::SignedIn);
        }
        let gh = self.accounts.gh_program().ok_or_else(login::cli_missing)?;
        let accounts = Arc::clone(&self.accounts);
        self.login
            .start(
                gh,
                Box::new(move || {
                    Box::pin(async move {
                        accounts.forget_cli_answer().await;
                        on_signed_in().await;
                    })
                }),
            )
            .await
    }

    /// Stops a sign-in that waits for the operator.
    pub(crate) fn cancel_sign_in(&self) {
        self.login.cancel();
    }

    /// GitHub as the account this machine has, if it has one.
    pub(crate) async fn api(&self) -> Option<GithubApi> {
        let token = self.accounts.token().await?;
        Some(GithubApi {
            http: self.http.read().unwrap_or_else(|e| e.into_inner()).clone(),
            base: self.base.read().unwrap_or_else(|e| e.into_inner()).clone(),
            token,
            accounts: Arc::clone(&self.accounts),
        })
    }

    /// Points requests at a stand-in for GitHub and chooses which accounts to read.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn use_github_for_tests(
        &self,
        base: &str,
        gh: Option<std::path::PathBuf>,
        env: bool,
    ) {
        *self.base.write().unwrap_or_else(|e| e.into_inner()) = base.to_owned();
        *self.http.write().unwrap_or_else(|e| e.into_inner()) = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .unwrap_or_default();
        self.accounts.set_sources_for_tests(gh, env);
    }
}
