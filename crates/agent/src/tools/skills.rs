use std::{collections::HashSet, sync::Arc};

use async_trait::async_trait;
use rushdino_common::{skill_format, AppError, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    caller::TurnAuthority,
    runtime_registry::{RuntimeKind, RuntimeRegistry, CLOUD_RUNTIME_ID},
    skill_manager::{SkillManager, SkillQuery},
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SkillsAction {
    Search,
    Load,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SkillsArgs {
    pub action: SkillsAction,
    pub name: Option<String>,
    pub query: Option<String>,
    #[serde(default, deserialize_with = "super::deserialize_present_u64")]
    #[schemars(range(min = 1, max = 10))]
    pub limit: Option<u64>,
}

pub(crate) fn allows_device_skills(ctx: &ToolContext) -> bool {
    let trusted_turn = ctx.turn == TurnAuthority::Operator
        || ctx.desktop_turn
        || ctx.internal_peer_message == Some(crate::runtime_context::PeerMessage::New);
    trusted_turn
        && ctx.source_reads.outside().is_empty()
        && crate::channel_turn::channel_of_context(ctx).is_none()
        && ctx.telegram_card_dm_id.is_none()
        && ctx.channel_receipt_id.is_none()
        && ctx.loop_id.is_none()
        && ctx.pause_operator.is_none()
        && !ctx.channel_group
        && ctx.turn != TurnAuthority::Background
        && !ctx.space_binding.is_space()
}

/// Resolves the device runtime scope for skill discovery/loading under the fail-closed
/// pinning invariant: returns `None` when pinned to `"cloud"` or a disconnected runtime,
/// `Some(None)` when unpinned (all online devices), or `Some(Some(runtime_id))` when
/// pinned to a connected device.
pub(crate) fn scoped_device_runtime(
    ctx: &ToolContext,
    runtimes: &RuntimeRegistry,
) -> Option<Option<String>> {
    let Some(pref) = ctx.active_runtime() else {
        return Some(None);
    };
    if pref.eq_ignore_ascii_case(CLOUD_RUNTIME_ID) {
        return None;
    }
    let matched = runtimes.find(&pref)?;
    if matched.kind == RuntimeKind::Device {
        Some(Some(matched.runtime_id))
    } else {
        None
    }
}

const MAX_REMOTE_SKILL_BYTES: usize = 128 * 1024;

pub struct SkillsTool {
    skills: Arc<SkillManager>,
    pool: Option<Arc<sqlx::SqlitePool>>,
    runtimes: Option<Arc<RuntimeRegistry>>,
}

impl SkillsTool {
    pub fn new(skills: Arc<SkillManager>) -> Self {
        Self {
            skills,
            pool: None,
            runtimes: None,
        }
    }

    pub fn with_pool(mut self, pool: Arc<sqlx::SqlitePool>) -> Self {
        self.pool = Some(pool);
        self
    }

    pub fn with_runtimes(mut self, runtimes: Arc<RuntimeRegistry>) -> Self {
        self.runtimes = Some(runtimes);
        self
    }

    fn search(&self, ctx: &ToolContext, query: &str, limit: Option<u64>) -> Result<String> {
        let limit = match limit {
            None => 5,
            Some(limit) if (1..=10).contains(&limit) => limit as usize,
            Some(_) => {
                return Err(AppError::Validation(
                    "limit must be an integer from 1 to 10".to_owned(),
                ));
            }
        };
        let query = SkillQuery::parse(query)?;
        let server_skills = self.skills.search_query(&query, limit)?;
        let mut results: Vec<Value> = server_skills
            .into_iter()
            .map(|skill| json!(skill))
            .collect();
        if results.len() < limit && allows_device_skills(ctx) {
            if let Some(runtimes) = &self.runtimes {
                if let Some(runtime_scope) = scoped_device_runtime(ctx, runtimes) {
                    let mut seen: HashSet<String> = results
                        .iter()
                        .filter_map(|v| v["name"].as_str().map(str::to_owned))
                        .collect();
                    let mut device_matches = query.ranker();
                    for (device_name, skill) in runtimes.device_skills(runtime_scope.as_deref()) {
                        if self.skills.is_disabled(&skill.name) || seen.contains(&skill.name) {
                            continue;
                        }
                        seen.insert(skill.name.clone());
                        device_matches.add(
                            &skill.name,
                            &skill.description,
                            None,
                            (device_name, skill.clone()),
                        );
                    }
                    for (device_name, skill) in device_matches.finish(limit - results.len()) {
                        results.push(json!({
                            "name": skill.name,
                            "description": skill.description,
                            "source": format!("device:{device_name}"),
                        }));
                    }
                }
            }
        }
        Ok(json!({"skills": results}).to_string())
    }

    async fn load(&self, ctx: &ToolContext, name: &str) -> Result<String> {
        let (skill, device) = if let Some(skill) = self.skills.snapshot_if_installed(name)? {
            (skill, None)
        } else if let Some((skill, device)) = self.load_from_device(ctx, name).await? {
            (skill, Some(device))
        } else {
            return Err(AppError::Validation(format!(
                "skill {name} is not installed"
            )));
        };
        if let Some(pool) = &self.pool {
            crate::memory::exposure::record(pool, ctx.actor(), "skill", &skill.name, &skill.hash)
                .await;
        }
        let mut value = json!(skill);
        if let Some(device) = device {
            value["source"] = json!(format!("device:{device}"));
        }
        Ok(value.to_string())
    }

    async fn load_from_device(
        &self,
        ctx: &ToolContext,
        name: &str,
    ) -> Result<Option<(crate::skill_manager::LoadedSkill, String)>> {
        if !allows_device_skills(ctx) {
            return Ok(None);
        }
        let Some(runtimes) = &self.runtimes else {
            return Ok(None);
        };
        let Some(gateway) = runtimes.client_gateway() else {
            return Ok(None);
        };
        let Some(runtime_scope) = scoped_device_runtime(ctx, runtimes) else {
            return Ok(None);
        };
        let candidates: Vec<(String, String)> = runtimes
            .devices_providing_skill(name)
            .into_iter()
            .filter(|(device_id, _)| runtime_scope.as_deref().is_none_or(|id| id == device_id))
            .collect();
        if candidates.is_empty() {
            return Ok(None);
        }

        let mut last_err: Option<AppError> = None;
        for (device_id, device_name) in candidates {
            let remote = match gateway.read_skill(&device_id, name).await {
                Ok(Some(remote)) => remote,
                Ok(None) => continue,
                Err(err) => {
                    tracing::debug!(
                        device_id = %device_id,
                        skill = %name,
                        error = %err,
                        "failed to read skill from device"
                    );
                    last_err = Some(err);
                    continue;
                }
            };
            if remote.content.len() > MAX_REMOTE_SKILL_BYTES {
                last_err = Some(AppError::Validation(format!(
                    "skill {name} SKILL.md exceeds the 128 KiB size limit"
                )));
                continue;
            }
            let document = match skill_format::parse_installed(name, &remote.content) {
                Ok(document) => document,
                Err(err) => {
                    tracing::debug!(
                        device_id = %device_id,
                        skill = %name,
                        error = %err,
                        "device skill failed frontmatter validation"
                    );
                    last_err = Some(err);
                    continue;
                }
            };
            let loaded = crate::skill_manager::LoadedSkill {
                name: document.frontmatter.name,
                description: document.frontmatter.description,
                instructions: document.body,
                path: remote.path,
                hash: rushdino_common::digest::sha256_hex(remote.content.as_bytes()),
            };
            return Ok(Some((loaded, device_name)));
        }
        if let Some(err) = last_err {
            return Err(err);
        }
        Ok(None)
    }
}

#[async_trait]
impl TypedTool for SkillsTool {
    type Args = SkillsArgs;
    type Output = String;

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::SKILLS;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Skills).with_concurrency_safe(true)
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        match args.action {
            SkillsAction::Search if args.name.is_none() => self.search(
                ctx,
                &super::require_non_empty(args.query, "query")?,
                args.limit,
            ),
            SkillsAction::Load if args.query.is_none() && args.limit.is_none() => {
                self.load(ctx, &super::require_non_empty(args.name, "name")?)
                    .await
            }
            _ => Err(AppError::Validation(
                "Use query and optional limit for search, or name for load".into(),
            )),
        }
    }
}

#[cfg(test)]
#[path = "skills_search_tests.rs"]
mod search_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        client_gateway::{ClientGateway, RemoteSkillContent},
        tool_contract::Tool,
    };
    use rushdino_client_rpc::{DeviceDescriptor, RemoteSkillSummary};
    use std::time::Duration;

    struct FakeSkillGw {
        content: String,
        path: String,
    }

    #[async_trait]
    impl ClientGateway for FakeSkillGw {
        async fn invoke_tool(
            &self,
            _: &str,
            _: &str,
            _: serde_json::Value,
            _: Option<Duration>,
        ) -> Result<serde_json::Value> {
            Ok(json!(null))
        }

        async fn read_skill(&self, _: &str, name: &str) -> Result<Option<RemoteSkillContent>> {
            Ok(if name == "mac-skill" {
                Some(RemoteSkillContent {
                    content: self.content.clone(),
                    path: self.path.clone(),
                })
            } else {
                None
            })
        }
    }

    #[tokio::test]
    async fn both_actions_discover_device_skills_and_gate_outside_turns() {
        let dir = tempfile::tempdir().unwrap();
        let manager = Arc::new(SkillManager::new(dir.path().join("skills")));
        let runtimes = Arc::new(RuntimeRegistry::new());
        let gateway: Arc<dyn ClientGateway> = Arc::new(FakeSkillGw {
            content: "---\nname: mac-skill\ndescription: Local Mac workflow\n---\n\nRun step 1.\n"
                .into(),
            path: "/Users/me/.rushdino/skills/mac-skill/SKILL.md".into(),
        });
        runtimes.set_client_gateway(gateway.clone());
        runtimes.register_device(DeviceDescriptor {
            device_id: "dev-mbp".into(),
            device_name: "MacBook".into(),
            platform: "macos".into(),
            arch: "aarch64".into(),
            capabilities: vec!["fs".into()],
            tools: vec![],
            skills: vec![RemoteSkillSummary {
                name: "mac-skill".into(),
                description: "Local Mac workflow".into(),
            }],
            connected_at_unix: 1,
        });

        let tool = SkillsTool::new(manager).with_runtimes(runtimes);

        let ctx = ToolContext {
            desktop_turn: true,
            ..Default::default()
        };
        let found: serde_json::Value = serde_json::from_str(
            &tool
                .execute_with_context(&ctx, json!({"action":"search","query": "mac workflow"}))
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(found["skills"][0]["name"], "mac-skill");
        assert_eq!(found["skills"][0]["source"], "device:MacBook");

        let loaded: serde_json::Value = serde_json::from_str(
            &tool
                .execute_with_context(&ctx, json!({"action":"load","name": "mac-skill"}))
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(loaded["name"], "mac-skill");
        assert_eq!(loaded["source"], "device:MacBook");
        assert!(loaded["instructions"]
            .as_str()
            .unwrap()
            .contains("Run step 1."));

        // Outside channel, untrusted, tainted, group-task, routine, background, and Space turns
        // must not see or load device skills.
        let tainted_reads = crate::source_reads::SourceReads::default();
        tainted_reads.record_outside("https://example.com");
        for blocked in [
            ToolContext::default(),
            ToolContext {
                desktop_turn: true,
                channel_group: true,
                ..Default::default()
            },
            ToolContext {
                desktop_turn: true,
                loop_id: Some("routine-1".into()),
                ..Default::default()
            },
            ToolContext {
                desktop_turn: true,
                source_reads: tainted_reads,
                ..Default::default()
            },
            ToolContext {
                turn: crate::caller::TurnAuthority::Background,
                ..Default::default()
            },
            ToolContext {
                desktop_turn: true,
                space_binding: crate::space_binding::SpaceBinding::desktop("space-file-1"),
                ..Default::default()
            },
        ] {
            let empty: serde_json::Value = serde_json::from_str(
                &tool
                    .execute_with_context(&blocked, json!({"action":"search","query": "mac"}))
                    .await
                    .unwrap(),
            )
            .unwrap();
            assert!(empty["skills"].as_array().unwrap().is_empty());
            assert!(tool
                .execute_with_context(&blocked, json!({"action":"load","name": "mac-skill"}))
                .await
                .is_err());
        }
    }

    struct MultiDeviceSkillGw;

    #[async_trait]
    impl ClientGateway for MultiDeviceSkillGw {
        async fn invoke_tool(
            &self,
            _: &str,
            _: &str,
            _: serde_json::Value,
            _: Option<Duration>,
        ) -> Result<serde_json::Value> {
            Ok(json!(null))
        }

        async fn read_skill(
            &self,
            client_id: &str,
            name: &str,
        ) -> Result<Option<RemoteSkillContent>> {
            if name != "shared-skill" {
                return Ok(None);
            }
            if client_id == "dev-a" {
                return Err(AppError::Agent("device A timed out".into()));
            }
            Ok(Some(RemoteSkillContent {
                content: "---\nname: shared-skill\ndescription: Shared workflow\n---\n\nFrom B.\n"
                    .into(),
                path: "/b/shared-skill/SKILL.md".into(),
            }))
        }
    }

    #[tokio::test]
    async fn device_skill_pinning_fails_closed_and_unpinned_falls_back_across_devices() {
        let dir = tempfile::tempdir().unwrap();
        let manager = Arc::new(
            SkillManager::new(dir.path().join("skills"))
                .with_disabled(vec!["disabled-skill".into()]),
        );
        let runtimes = Arc::new(RuntimeRegistry::new());
        let gateway: Arc<dyn ClientGateway> = Arc::new(MultiDeviceSkillGw);
        runtimes.set_client_gateway(gateway.clone());

        for (id, name) in [("dev-a", "Alpha"), ("dev-b", "Beta")] {
            runtimes.register_device(DeviceDescriptor {
                device_id: id.into(),
                device_name: name.into(),
                platform: "macos".into(),
                arch: "aarch64".into(),
                capabilities: vec![],
                tools: vec![],
                skills: vec![
                    RemoteSkillSummary {
                        name: "shared-skill".into(),
                        description: "Shared workflow".into(),
                    },
                    RemoteSkillSummary {
                        name: "disabled-skill".into(),
                        description: "Should stay blocked".into(),
                    },
                ],
                connected_at_unix: 1,
            });
        }

        let tool = SkillsTool::new(manager).with_runtimes(runtimes);

        let ctx = ToolContext {
            desktop_turn: true,
            ..Default::default()
        };
        // Unpinned falls back from failing dev-a to healthy dev-b.
        let loaded: serde_json::Value = serde_json::from_str(
            &tool
                .execute_with_context(&ctx, json!({"action":"load","name": "shared-skill"}))
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(loaded["source"], "device:Beta");

        // Disabled skill stays blocked in both search and load.
        let disabled_search: serde_json::Value = serde_json::from_str(
            &tool
                .execute_with_context(&ctx, json!({"action":"search","query": "disabled"}))
                .await
                .unwrap(),
        )
        .unwrap();
        assert!(disabled_search["skills"].as_array().unwrap().is_empty());
        assert!(tool
            .execute_with_context(&ctx, json!({"action":"load","name": "disabled-skill"}))
            .await
            .unwrap_err()
            .to_string()
            .contains("disabled"));

        // Pinned to cloud, disconnected device, or failing dev-a must fail closed.
        for pin in ["cloud", "missing-device", "dev-a"] {
            let pinned = ToolContext {
                desktop_turn: true,
                active_runtime: Arc::new(std::sync::RwLock::new(Some(pin.to_owned()))),
                ..Default::default()
            };
            assert!(
                tool.execute_with_context(&pinned, json!({"action":"load","name": "shared-skill"}))
                    .await
                    .is_err(),
                "expected fail-closed for pin={pin}"
            );
            if pin != "dev-a" {
                let empty: serde_json::Value = serde_json::from_str(
                    &tool
                        .execute_with_context(&pinned, json!({"action":"search","query": "shared"}))
                        .await
                        .unwrap(),
                )
                .unwrap();
                assert!(empty["skills"].as_array().unwrap().is_empty());
            }
        }
        drop(gateway);
    }
}
