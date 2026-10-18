//! `.rushdino/environment.toml` version 1. Sections the runtime cannot honour yet are refused
//! at admission rather than ignored.
use std::time::Duration;

use figment::{
    providers::{Format, Toml},
    Figment,
};
use serde::Deserialize;

use rushdino_common::{AppError, Result};

#[cfg(test)]
#[path = "spec_tests.rs"]
mod tests;

pub(crate) const SPEC_PATH: &str = ".rushdino/environment.toml";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PortRequest {
    Auto,
    Fixed(u16),
}

#[derive(Debug, Clone)]
pub(crate) struct ServiceSpec {
    pub name: String,
    pub run: String,
    pub port: PortRequest,
    pub ready_http: Option<String>,
    pub ready_timeout: Duration,
    pub primary: bool,
}

/// `[access] proxy`: which listener serves the environment's URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyRequest {
    /// `shared` while the web listener runs, `dedicated` otherwise.
    Auto,
    Shared,
    Dedicated,
}

impl ProxyRequest {
    pub fn parse(text: &str) -> Result<Self> {
        match text {
            "auto" => Ok(Self::Auto),
            "shared" => Ok(Self::Shared),
            "dedicated" => Ok(Self::Dedicated),
            other => Err(AppError::Validation(format!(
                "proxy must be auto, shared or dedicated, not {other:?}"
            ))),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Spec {
    pub setup: Vec<String>,
    pub setup_timeout: Duration,
    pub services: Vec<ServiceSpec>,
    pub proxy: ProxyRequest,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSpec {
    version: u32,
    #[serde(default)]
    setup: Option<RawSetup>,
    #[serde(default)]
    services: Vec<RawService>,
    #[serde(default)]
    access: Option<RawAccess>,
    #[serde(default)]
    data: Option<RawData>,
    #[serde(default)]
    teardown: Option<figment::value::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSetup {
    #[serde(default)]
    run: Vec<String>,
    #[serde(default)]
    timeout_s: Option<u64>,
    #[serde(default)]
    cache_key: Vec<String>,
    #[serde(default)]
    copy_from_source: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawService {
    name: String,
    run: String,
    #[serde(default)]
    port: Option<String>,
    #[serde(default)]
    ready: Option<RawReady>,
    #[serde(default)]
    primary: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawReady {
    #[serde(default)]
    http: Option<String>,
    #[serde(default)]
    timeout_s: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAccess {
    #[serde(default)]
    proxy: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawData {
    strategy: String,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    seed: Option<String>,
}

fn invalid(message: impl Into<String>) -> AppError {
    AppError::Validation(format!("{SPEC_PATH}: {}", message.into()))
}

fn not_yet(what: &str) -> AppError {
    invalid(format!(
        "{what} is not supported by this RushDino version yet"
    ))
}

impl Spec {
    pub(crate) fn parse(text: &str) -> Result<Self> {
        let raw: RawSpec = Figment::from(Toml::string(text))
            .extract()
            .map_err(|error| invalid(error.to_string()))?;
        if raw.version != 1 {
            return Err(invalid(format!(
                "version {} is not supported; use version = 1",
                raw.version
            )));
        }
        if raw.teardown.is_some() {
            return Err(not_yet("[teardown]"));
        }
        if let Some(data) = &raw.data {
            if data.strategy != "none" || data.source.is_some() || data.seed.is_some() {
                return Err(not_yet("[data] other than strategy = \"none\""));
            }
        }
        let proxy = match raw.access.and_then(|access| access.proxy) {
            None => ProxyRequest::Auto,
            Some(text) => ProxyRequest::parse(&text).map_err(|_| {
                invalid(format!(
                    "[access] proxy must be auto, shared or dedicated, not {text:?}"
                ))
            })?,
        };
        let setup = raw.setup.unwrap_or(RawSetup {
            run: Vec::new(),
            timeout_s: None,
            cache_key: Vec::new(),
            copy_from_source: Vec::new(),
        });
        if !setup.cache_key.is_empty() {
            return Err(not_yet("[setup] cache_key"));
        }
        if !setup.copy_from_source.is_empty() {
            return Err(not_yet("[setup] copy_from_source"));
        }
        let services = raw
            .services
            .into_iter()
            .map(ServiceSpec::from_raw)
            .collect::<Result<Vec<_>>>()?;
        if services.is_empty() {
            return Err(invalid("declare at least one [[services]] entry"));
        }
        for (index, service) in services.iter().enumerate() {
            if services[..index].iter().any(|s| s.name == service.name) {
                return Err(invalid(format!(
                    "service {:?} is declared twice",
                    service.name
                )));
            }
        }
        let mut services = services;
        match services.iter().filter(|s| s.primary).count() {
            0 if services.len() == 1 => services[0].primary = true,
            1 => {}
            _ => {
                return Err(invalid(
                    "mark exactly one service with primary = true; its URL is the prototype's",
                ))
            }
        }
        Ok(Self {
            setup: setup.run,
            setup_timeout: Duration::from_secs(setup.timeout_s.unwrap_or(600)),
            services,
            proxy,
        })
    }

    #[cfg(test)]
    pub(crate) fn primary(&self) -> &ServiceSpec {
        self.services
            .iter()
            .find(|s| s.primary)
            .expect("parse guarantees one primary service")
    }
}

impl ServiceSpec {
    fn from_raw(raw: RawService) -> Result<Self> {
        let valid_name = !raw.name.is_empty()
            && raw.name.len() <= 32
            && raw
                .name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !valid_name {
            return Err(invalid(format!(
                "service name {:?} must be 1-32 lowercase letters, digits or '-'",
                raw.name
            )));
        }
        if raw.run.trim().is_empty() {
            return Err(invalid(format!("service {:?} has an empty run", raw.name)));
        }
        let port = match raw.port.as_deref() {
            None | Some("auto") => PortRequest::Auto,
            Some(text) => text
                .strip_prefix("fixed:")
                .and_then(|n| n.parse::<u16>().ok())
                .filter(|n| *n > 0)
                .map(PortRequest::Fixed)
                .ok_or_else(|| {
                    invalid(format!(
                        "service {:?} port must be \"auto\" or \"fixed:<port>\", not {text:?}",
                        raw.name
                    ))
                })?,
        };
        let (ready_http, ready_timeout) = match raw.ready {
            Some(ready) => (ready.http, ready.timeout_s),
            None => (None, None),
        };
        Ok(Self {
            name: raw.name,
            run: raw.run,
            port,
            ready_http,
            ready_timeout: Duration::from_secs(ready_timeout.unwrap_or(60)),
            primary: raw.primary,
        })
    }
}
