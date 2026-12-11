//! Railway resource discovery and one-time bootstrap for a selected service.

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::time::Duration;

const API: &str = "https://backboard.railway.com/graphql/v2";

#[derive(Clone, Debug)]
pub struct RailwayTarget {
    pub label: String,
    pub url: String,
    pub project_id: String,
    pub environment_id: String,
    pub service_id: String,
}

#[derive(Deserialize)]
struct GraphqlResponse<T> {
    data: Option<T>,
    #[serde(default)]
    errors: Vec<serde::de::IgnoredAny>,
}

async fn query<T: DeserializeOwned>(
    token: &str,
    query: &str,
    variables: Value,
) -> Result<T, String> {
    let client = reqwest::Client::builder()
        .user_agent(concat!("RushDino/", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|_| "Could not initialize Railway connection".to_owned())?;
    let response = client
        .post(API)
        .bearer_auth(token)
        .json(&json!({ "query": query, "variables": variables }))
        .send()
        .await
        .map_err(|_| "Could not reach Railway".to_owned())?;
    if !response.status().is_success() {
        return Err(format!("Railway request failed ({})", response.status()));
    }
    let body: GraphqlResponse<T> = response
        .json()
        .await
        .map_err(|_| "Railway returned an invalid response".to_owned())?;
    if !body.errors.is_empty() {
        return Err("Railway could not access the requested resources. Check the granted project and permissions.".to_owned());
    }
    body.data
        .ok_or_else(|| "Railway returned an invalid response".to_owned())
}

fn connection(value: &Value) -> Result<&Vec<Value>, String> {
    if value
        .pointer("/pageInfo/hasNextPage")
        .and_then(Value::as_bool)
        != Some(false)
    {
        return Err("Railway returned an incomplete resource list".to_owned());
    }
    value
        .get("edges")
        .and_then(Value::as_array)
        .ok_or_else(|| "Railway returned an invalid resource list".to_owned())
}

fn field<'a>(value: &'a Value, name: &str) -> Result<&'a str, String> {
    value
        .get(name)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Railway returned an invalid resource".to_owned())
}

pub(super) fn railway_url(domain: &str) -> Option<String> {
    let host = domain.strip_suffix(".up.railway.app")?;
    if host.is_empty()
        || host.len() > 63
        || host.starts_with('-')
        || host.ends_with('-')
        || !host
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return None;
    }
    Some(format!("https://{domain}"))
}

pub async fn list(token: &str) -> Result<Vec<RailwayTarget>, String> {
    let mut result = Vec::new();
    let data: Value = query(
        token,
        r#"query { externalWorkspaces { projects { id name } } }"#,
        json!({}),
    )
    .await?;
    let workspaces = data
        .get("externalWorkspaces")
        .and_then(Value::as_array)
        .ok_or_else(|| "Railway returned an invalid workspace list".to_owned())?;
    for workspace in workspaces {
        let projects = workspace
            .get("projects")
            .and_then(Value::as_array)
            .ok_or_else(|| "Railway returned an invalid project list".to_owned())?;
        for selected in projects {
            let id = field(selected, "id")?;
            let details: Value = query(token, r#"query Project($id: String!) {
              project(id: $id) { id name environments { edges { node { id name
                serviceInstances { edges { node { environmentId serviceId serviceName domains { serviceDomains { domain } } } } pageInfo { hasNextPage } }
              } } pageInfo { hasNextPage } } }
            }"#, json!({"id": id})).await?;
            let project = details
                .get("project")
                .ok_or_else(|| "Railway returned an invalid project".to_owned())?;
            result.extend(project_targets(id, project)?);
        }
    }
    Ok(result)
}

fn project_targets(selected_id: &str, project: &Value) -> Result<Vec<RailwayTarget>, String> {
    let project_id = field(project, "id")?;
    if project_id != selected_id {
        return Err("Railway returned a mismatched project".to_owned());
    }
    let project_name = field(project, "name")?;
    let mut targets = Vec::new();
    for edge in connection(&project["environments"])? {
        let environment = &edge["node"];
        let environment_id = field(environment, "id")?;
        let environment_name = field(environment, "name")?;
        for edge in connection(&environment["serviceInstances"])? {
            let instance = &edge["node"];
            if field(instance, "environmentId")? != environment_id {
                return Err("Railway returned a mismatched service environment".to_owned());
            }
            let service_id = field(instance, "serviceId")?;
            let service_name = field(instance, "serviceName")?;
            let domains = instance
                .pointer("/domains/serviceDomains")
                .and_then(Value::as_array)
                .ok_or_else(|| "Railway returned an invalid domain list".to_owned())?;
            for domain in domains {
                if let Some(url) = domain
                    .get("domain")
                    .and_then(Value::as_str)
                    .and_then(railway_url)
                {
                    targets.push(RailwayTarget {
                        label: format!(
                            "{project_name} / {environment_name} / {service_name} ({url})"
                        ),
                        url,
                        project_id: project_id.to_owned(),
                        environment_id: environment_id.to_owned(),
                        service_id: service_id.to_owned(),
                    });
                }
            }
        }
    }
    Ok(targets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_instance_domains_bind_to_their_project_environment_and_service() {
        let project = json!({"id":"p1", "name":"project", "environments":{"pageInfo":{"hasNextPage":false}, "edges":[
            {"node":{"id":"prod", "name":"production", "serviceInstances":{"pageInfo":{"hasNextPage":false}, "edges":[
                {"node":{"environmentId":"prod", "serviceId":"api", "serviceName":"api", "domains":{"serviceDomains":[{"domain":"api.up.railway.app"}, {"domain":"api.example.com"}]}}}
            ]}}},
            {"node":{"id":"stage", "name":"staging", "serviceInstances":{"pageInfo":{"hasNextPage":false}, "edges":[
                {"node":{"environmentId":"stage", "serviceId":"worker", "serviceName":"worker", "domains":{"serviceDomains":[{"domain":"worker.up.railway.app"}]}}}
            ]}}}
        ]}});
        let targets = project_targets("p1", &project).unwrap();
        assert_eq!(targets.len(), 2);
        assert_eq!(
            (
                &*targets[0].project_id,
                &*targets[0].environment_id,
                &*targets[0].service_id,
                &*targets[0].url
            ),
            ("p1", "prod", "api", "https://api.up.railway.app")
        );
        assert_eq!(
            (
                &*targets[1].project_id,
                &*targets[1].environment_id,
                &*targets[1].service_id,
                &*targets[1].url
            ),
            ("p1", "stage", "worker", "https://worker.up.railway.app")
        );
        assert!(project_targets("other", &project).is_err());
        let mut mismatched = project;
        mismatched["environments"]["edges"][0]["node"]["serviceInstances"]["edges"][0]["node"]["environmentId"] =
            json!("stage");
        assert!(project_targets("p1", &mismatched).is_err());
    }

    #[test]
    fn domain_must_be_a_canonical_railway_host() {
        for domain in [
            "https://api.up.railway.app",
            "api.up.railway.app.evil.test",
            "api.up.railway.app:443",
            "nested.api.up.railway.app",
            "-api.up.railway.app",
            "API.up.railway.app",
        ] {
            assert!(railway_url(domain).is_none(), "accepted {domain}");
        }
        assert_eq!(
            railway_url("api-12.up.railway.app").as_deref(),
            Some("https://api-12.up.railway.app")
        );
    }
}
