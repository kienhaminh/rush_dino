//! Resolve tool calls to cloud or connected device runtimes.

use std::{path::Path, sync::Arc};

use crate::{
    runtime_context::ToolExecutionContext,
    runtime_registry::{RuntimeDescriptor, RuntimeKind, CLOUD_RUNTIME_ID},
    tool_contract::{Tool, ToolInvocation},
    tool_registry::ToolRegistry,
};

#[derive(Clone)]
pub struct ResolvedRoute {
    pub runtime_id: String,
    pub runtime_kind: RuntimeKind,
    pub tool: Arc<dyn Tool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteError {
    NotFound,
    AmbiguousRuntime {
        tool_name: String,
        available: Vec<String>,
    },
}

pub struct ExecutionRouter;

impl ExecutionRouter {
    /// Resolves which runtime (`Cloud` or a specific connected `Device`) should execute `invocation`.
    pub fn resolve(
        registry: &ToolRegistry,
        invocation: &ToolInvocation,
    ) -> std::result::Result<ResolvedRoute, RouteError> {
        let name = invocation.tool_name.as_str();
        let cloud = registry.get_cloud(name);
        if name == "read"
            && invocation.arguments["path"]
                .as_str()
                .is_some_and(|s| s.starts_with("rushdino://space/"))
            && registry.get_cloud("space").is_none()
        {
            return Err(RouteError::NotFound);
        }

        // Pinned Space missions never escape to a client device; Desktop Space file chats
        // follow `SpaceBinding::allows_client_tool` (further restricted to user-supplied
        // paths in `action_review::check_scope`).
        let cloud_only = !invocation.context.space_binding.allows_client_tool(name)
            || (name == "read"
                && invocation.arguments["path"]
                    .as_str()
                    .is_some_and(|p| p.starts_with("rushdino://")));
        if cloud_only {
            return cloud
                .map(|tool| ResolvedRoute {
                    runtime_id: CLOUD_RUNTIME_ID.to_owned(),
                    runtime_kind: RuntimeKind::Cloud,
                    tool,
                })
                .ok_or(RouteError::NotFound);
        }

        if let Some(pref) = invocation.context.active_runtime() {
            match registry.runtimes().find(&pref) {
                Some(rt) => match rt.kind {
                    RuntimeKind::Cloud => {
                        return cloud
                            .filter(|tool| tool.offered(&invocation.context))
                            .map(|tool| ResolvedRoute {
                                runtime_id: CLOUD_RUNTIME_ID.to_owned(),
                                runtime_kind: RuntimeKind::Cloud,
                                tool,
                            })
                            .ok_or(RouteError::NotFound);
                    }
                    RuntimeKind::Device => {
                        if let Some(tool) = registry.get_client(name, Some(&rt.runtime_id)) {
                            if tool.offered(&invocation.context) {
                                return Ok(ResolvedRoute {
                                    runtime_id: rt.runtime_id,
                                    runtime_kind: RuntimeKind::Device,
                                    tool,
                                });
                            }
                        }
                        return cloud
                            .filter(|tool| tool.offered(&invocation.context))
                            .map(|tool| ResolvedRoute {
                                runtime_id: CLOUD_RUNTIME_ID.to_owned(),
                                runtime_kind: RuntimeKind::Cloud,
                                tool,
                            })
                            .ok_or(RouteError::NotFound);
                    }
                },
                None => {
                    // Pinned runtime disconnected: allow cloud-only tools, fail closed for tools
                    // provided by another device so we never silently reroute to the wrong machine.
                    let client_routed =
                        !registry.runtimes().device_names_providing(name).is_empty()
                            && (name == "bash"
                                || !matches!(
                                    name,
                                    "read" | "edit" | "write" | "glob" | "grep" | "view_image"
                                )
                                || should_route_to_client(
                                    name,
                                    &invocation.arguments,
                                    &invocation.context,
                                ));
                    if client_routed {
                        return Err(RouteError::NotFound);
                    }
                    return cloud
                        .filter(|tool| tool.offered(&invocation.context))
                        .map(|tool| ResolvedRoute {
                            runtime_id: CLOUD_RUNTIME_ID.to_owned(),
                            runtime_kind: RuntimeKind::Cloud,
                            tool,
                        })
                        .ok_or(RouteError::NotFound);
                }
            }
        }

        // Collect all connected devices that provide `name` and are offered in this context.
        let offered_devices: Vec<(RuntimeDescriptor, Arc<dyn Tool>)> = registry
            .runtimes()
            .devices()
            .into_iter()
            .filter_map(|dev| {
                let tool = registry.get_client(name, Some(&dev.runtime_id))?;
                tool.offered(&invocation.context).then_some((dev, tool))
            })
            .collect();

        match (cloud, offered_devices.len()) {
            (Some(cloud_tool), 0) => Ok(ResolvedRoute {
                runtime_id: CLOUD_RUNTIME_ID.to_owned(),
                runtime_kind: RuntimeKind::Cloud,
                tool: cloud_tool,
            }),
            (None, 0) => Err(RouteError::NotFound),
            (None, 1) => {
                let (dev, tool) = offered_devices.into_iter().next().expect("len == 1");
                Ok(ResolvedRoute {
                    runtime_id: dev.runtime_id,
                    runtime_kind: RuntimeKind::Device,
                    tool,
                })
            }
            (None, _) => Err(RouteError::AmbiguousRuntime {
                tool_name: name.to_owned(),
                available: offered_devices
                    .into_iter()
                    .map(|(d, _)| format!("{} ({})", d.name, d.runtime_id))
                    .collect(),
            }),
            (Some(cloud_tool), n) => {
                if !should_route_to_client(name, &invocation.arguments, &invocation.context) {
                    return Ok(ResolvedRoute {
                        runtime_id: CLOUD_RUNTIME_ID.to_owned(),
                        runtime_kind: RuntimeKind::Cloud,
                        tool: cloud_tool,
                    });
                }
                if n == 1 {
                    let (dev, tool) = offered_devices.into_iter().next().expect("len == 1");
                    Ok(ResolvedRoute {
                        runtime_id: dev.runtime_id,
                        runtime_kind: RuntimeKind::Device,
                        tool,
                    })
                } else {
                    Err(RouteError::AmbiguousRuntime {
                        tool_name: name.to_owned(),
                        available: offered_devices
                            .into_iter()
                            .map(|(d, _)| format!("{} ({})", d.name, d.runtime_id))
                            .collect(),
                    })
                }
            }
        }
    }
}

fn should_route_to_client(
    tool_name: &str,
    args: &serde_json::Value,
    ctx: &ToolExecutionContext,
) -> bool {
    if !ctx.space_binding.allows_client_tool(tool_name) {
        return false;
    }
    let raw_target = match tool_name {
        "read" | "edit" | "write" | "glob" | "grep" | "view_image" => {
            args.get("path").and_then(|v| v.as_str())
        }
        "bash" => args.get("cwd").and_then(|v| v.as_str()),
        _ => return true,
    };

    let Some(raw) = raw_target.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };

    if raw == "~" || raw.starts_with("~/") || raw.starts_with("~\\") || is_windows_absolute(raw) {
        return true;
    }

    let path = Path::new(raw);
    if !path.is_absolute() {
        return false;
    }

    if let Some(workspace) = ctx.workspace_override.as_deref() {
        if path.starts_with(workspace) {
            return false;
        }
    }
    true
}

fn is_windows_absolute(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    raw.starts_with("\\\\")
        || (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && (bytes[2] == b'\\' || bytes[2] == b'/'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        client_gateway::{build_client_tools, ClientGateway},
        tool_contract::{ToolCategory, ToolContext, ToolMetadata},
    };
    use rushdino_client_rpc::{DeviceDescriptor, RemoteToolSpec};
    use serde_json::json;
    use std::time::Duration;

    struct DummyCloud(&'static str);
    #[async_trait::async_trait]
    impl Tool for DummyCloud {
        fn name(&self) -> &str {
            self.0
        }
        fn description(&self) -> &str {
            "cloud"
        }
        fn parameters(&self) -> serde_json::Value {
            json!({"type": "object"})
        }
        fn metadata(&self) -> ToolMetadata {
            ToolMetadata::builtin(self.0, ToolCategory::Files)
        }
        async fn execute_with_context(
            &self,
            _: &ToolContext,
            _: serde_json::Value,
        ) -> rushdino_common::Result<String> {
            Ok("cloud".into())
        }
    }

    struct DummyGw;
    #[async_trait::async_trait]
    impl ClientGateway for DummyGw {
        async fn invoke_tool(
            &self,
            _: &str,
            _: &str,
            _: serde_json::Value,
            _: Option<Duration>,
        ) -> rushdino_common::Result<serde_json::Value> {
            Ok(json!("device"))
        }
    }

    fn spec(name: &str) -> RemoteToolSpec {
        RemoteToolSpec {
            name: name.into(),
            description: name.into(),
            parameters: json!({"type": "object"}),
            category: Some("files".into()),
            concurrency_safe: true,
            timeout_secs: None,
        }
    }

    fn register_device(registry: &ToolRegistry, id: &str, name: &str, tools: Vec<&str>) {
        let specs: Vec<RemoteToolSpec> = tools.into_iter().map(spec).collect();
        let gw: Arc<dyn ClientGateway> = Arc::new(DummyGw);
        registry.runtimes().register_device(DeviceDescriptor {
            device_id: id.into(),
            device_name: name.into(),
            platform: "macos".into(),
            arch: "aarch64".into(),
            capabilities: vec!["fs".into()],
            tools: specs.clone(),
            skills: Vec::new(),
            connected_at_unix: 1,
        });
        let client_tools = build_client_tools(id, specs, gw);
        registry.replace_client_tools(id, client_tools);
    }

    #[test]
    fn tool_discovery_tracks_device_order_updates_and_disconnects() {
        let registry = ToolRegistry::new();
        register_device(&registry, "b", "Laptop", vec!["read"]);
        register_device(&registry, "a", "Desktop", vec!["read", "edit"]);
        let runtimes = registry.runtimes();
        assert_eq!(
            runtimes.device_names_providing("read"),
            ["Desktop", "Laptop"]
        );
        assert_eq!(runtimes.device_names_providing("edit"), ["Desktop"]);
        runtimes.update_device_tools("a", vec![spec("edit")]);
        assert_eq!(runtimes.device_names_providing("read"), ["Laptop"]);
        runtimes.unregister_device("b");
        assert!(runtimes.device_names_providing("read").is_empty());
    }

    #[test]
    fn router_handles_device_only_multi_runtime_preferred_and_ambiguous() {
        let registry = ToolRegistry::new();
        registry.register(DummyCloud("read"));
        registry.register(DummyCloud("bash"));
        register_device(
            &registry,
            "dev-mbp",
            "MacBook",
            vec!["read", "bash", "capcut_get_timeline"],
        );

        // 1. Device-only tool auto-resolves to MacBook
        let capcut = ToolInvocation {
            call_id: "1".into(),
            tool_name: "capcut_get_timeline".into(),
            arguments: json!({}),
            context: ToolContext::default(),
        };
        let route = ExecutionRouter::resolve(&registry, &capcut).unwrap();
        assert_eq!(route.runtime_id, "dev-mbp");
        assert_eq!(route.runtime_kind, RuntimeKind::Device);

        // 2. Overlapping `read`: relative -> Cloud, ~/ -> MacBook
        let rel_read = ToolInvocation {
            call_id: "2".into(),
            tool_name: "read".into(),
            arguments: json!({"path": "memory/note.md"}),
            context: ToolContext::default(),
        };
        assert_eq!(
            ExecutionRouter::resolve(&registry, &rel_read)
                .unwrap()
                .runtime_kind,
            RuntimeKind::Cloud
        );

        let home_read = ToolInvocation {
            call_id: "3".into(),
            tool_name: "read".into(),
            arguments: json!({"path": "~/Desktop/video.mp4"}),
            context: ToolContext::default(),
        };
        assert_eq!(
            ExecutionRouter::resolve(&registry, &home_read)
                .unwrap()
                .runtime_id,
            "dev-mbp"
        );

        // 3. active_runtime pins `bash` (even without cwd) to MacBook
        let ctx = ToolContext::default();
        ctx.set_active_runtime(Some("MacBook".into()));
        let pinned_bash = ToolInvocation {
            call_id: "4".into(),
            tool_name: "bash".into(),
            arguments: json!({"command": "uname"}),
            context: ctx,
        };
        assert_eq!(
            ExecutionRouter::resolve(&registry, &pinned_bash)
                .unwrap()
                .runtime_id,
            "dev-mbp"
        );

        // 4. Adding a second device offering `capcut_get_timeline` without preferred_runtime is ambiguous
        register_device(
            &registry,
            "dev-mini",
            "Mac Mini",
            vec!["read", "capcut_get_timeline"],
        );
        let err = ExecutionRouter::resolve(&registry, &capcut).err().unwrap();
        assert!(matches!(err, RouteError::AmbiguousRuntime { .. }));

        // 5. Fenced Space turns stay on Cloud even for ~/ paths or active_runtime
        let fenced_ctx = ToolContext {
            space_binding: crate::space_binding::SpaceBinding::legacy_pinned(
                "m-fenced",
                "/tmp/fenced",
            ),
            ..Default::default()
        };
        fenced_ctx.set_active_runtime(Some("MacBook".into()));
        let fenced_read = ToolInvocation {
            call_id: "5".into(),
            tool_name: "read".into(),
            arguments: json!({"path": "~/Desktop/video.mp4"}),
            context: fenced_ctx.clone(),
        };
        assert_eq!(
            ExecutionRouter::resolve(&registry, &fenced_read)
                .unwrap()
                .runtime_kind,
            RuntimeKind::Cloud
        );
        let fenced_capcut = ToolInvocation {
            call_id: "6".into(),
            tool_name: "capcut_get_timeline".into(),
            arguments: json!({}),
            context: fenced_ctx,
        };
        assert!(matches!(
            ExecutionRouter::resolve(&registry, &fenced_capcut),
            Err(RouteError::NotFound)
        ));

        // 6. Desktop Space file chats (`SpaceBinding::DesktopSpace`) allow client routing ONLY for `read`.
        let space_ctx = ToolContext {
            mission_id: Some("space-file-doc".into()),
            space_binding: crate::space_binding::SpaceBinding::desktop("space-file-doc"),
            ..Default::default()
        };
        let space_capcut = ToolInvocation {
            call_id: "7".into(),
            tool_name: "capcut_get_timeline".into(),
            arguments: json!({}),
            context: space_ctx.clone(),
        };
        assert!(matches!(
            ExecutionRouter::resolve(&registry, &space_capcut),
            Err(RouteError::NotFound)
        ));
        let space_bash_pinned = ToolContext {
            mission_id: Some("space-file-doc".into()),
            space_binding: crate::space_binding::SpaceBinding::desktop("space-file-doc"),
            ..Default::default()
        };
        space_bash_pinned.set_active_runtime(Some("MacBook".into()));
        let space_bash = ToolInvocation {
            call_id: "8".into(),
            tool_name: "bash".into(),
            arguments: json!({"command": "uname"}),
            context: space_bash_pinned,
        };
        assert_eq!(
            ExecutionRouter::resolve(&registry, &space_bash)
                .unwrap()
                .runtime_kind,
            RuntimeKind::Cloud
        );
        let space_read = ToolInvocation {
            call_id: "9".into(),
            tool_name: "read".into(),
            arguments: json!({"path": "~/Desktop/video.mp4"}),
            context: space_ctx,
        };
        assert!(matches!(
            ExecutionRouter::resolve(&registry, &space_read),
            Err(RouteError::AmbiguousRuntime { .. })
        ));
    }

    #[test]
    fn device_pin_falls_back_to_cloud_only_tools_and_routes_view_image() {
        use rushdino_providers::{types::AnthropicAuth, AnthropicProvider, Provider};

        let registry = ToolRegistry::new();
        registry.register(DummyCloud("memory"));
        registry.register(DummyCloud("bash"));
        registry.register(DummyCloud("view_image"));
        register_device(&registry, "dev-mbp", "MacBook", vec!["bash", "view_image"]);
        register_device(&registry, "dev-mini", "Mac Mini", vec!["mini_only"]);

        let vision_provider = Arc::new(Provider::Anthropic(AnthropicProvider::new(
            "test".into(),
            AnthropicAuth::ApiKey {
                api_key: "mock".into(),
            },
        )));

        // Pinned to MacBook: cloud-only `memory` falls back to Cloud, device tools go to MacBook,
        // and a tool provided only by Mac Mini still fails with NotFound.
        let pinned = ToolContext {
            turn_provider: Some(vision_provider.clone()),
            ..Default::default()
        };
        pinned.set_active_runtime(Some("MacBook".into()));

        let mem = ToolInvocation {
            call_id: "m1".into(),
            tool_name: "memory".into(),
            arguments: json!({}),
            context: pinned.clone(),
        };
        assert_eq!(
            ExecutionRouter::resolve(&registry, &mem)
                .unwrap()
                .runtime_kind,
            RuntimeKind::Cloud
        );

        let dev_view = ToolInvocation {
            call_id: "v1".into(),
            tool_name: "view_image".into(),
            arguments: json!({"path": "relative.png"}),
            context: pinned.clone(),
        };
        assert_eq!(
            ExecutionRouter::resolve(&registry, &dev_view)
                .unwrap()
                .runtime_id,
            "dev-mbp"
        );

        let other_dev = ToolInvocation {
            call_id: "o1".into(),
            tool_name: "mini_only".into(),
            arguments: json!({}),
            context: pinned,
        };
        assert!(matches!(
            ExecutionRouter::resolve(&registry, &other_dev),
            Err(RouteError::NotFound)
        ));

        // Without pinning: view_image routes relative paths to Cloud and ~/ or / paths to Device.
        let unpinned = ToolContext {
            turn_provider: Some(vision_provider.clone()),
            ..Default::default()
        };
        let rel_view = ToolInvocation {
            call_id: "v2".into(),
            tool_name: "view_image".into(),
            arguments: json!({"path": "shot.png"}),
            context: unpinned.clone(),
        };
        assert_eq!(
            ExecutionRouter::resolve(&registry, &rel_view)
                .unwrap()
                .runtime_kind,
            RuntimeKind::Cloud
        );
        for local_path in ["~/Desktop/frame.png", "/tmp/frame.png"] {
            let local_view = ToolInvocation {
                call_id: "v3".into(),
                tool_name: "view_image".into(),
                arguments: json!({"path": local_path}),
                context: unpinned.clone(),
            };
            assert_eq!(
                ExecutionRouter::resolve(&registry, &local_view)
                    .unwrap()
                    .runtime_id,
                "dev-mbp",
                "{local_path}"
            );
        }

        // DesktopSpace and LegacyPinnedFolder keep view_image on Cloud.
        for binding in [
            crate::space_binding::SpaceBinding::desktop("space-file-doc"),
            crate::space_binding::SpaceBinding::legacy_pinned("m-fenced", "/tmp/fenced"),
        ] {
            let ctx = ToolContext {
                space_binding: binding,
                turn_provider: Some(vision_provider.clone()),
                ..Default::default()
            };
            ctx.set_active_runtime(Some("MacBook".into()));
            let inv = ToolInvocation {
                call_id: "v4".into(),
                tool_name: "view_image".into(),
                arguments: json!({"path": "~/Desktop/frame.png"}),
                context: ctx,
            };
            assert_eq!(
                ExecutionRouter::resolve(&registry, &inv)
                    .unwrap()
                    .runtime_kind,
                RuntimeKind::Cloud
            );
        }
    }

    #[test]
    fn background_turn_falls_back_to_cloud_disconnected_pin_fails_closed_and_windows_paths_route() {
        struct UnofferedCloud(&'static str);
        #[async_trait::async_trait]
        impl Tool for UnofferedCloud {
            fn name(&self) -> &str {
                self.0
            }
            fn description(&self) -> &str {
                "cloud"
            }
            fn parameters(&self) -> serde_json::Value {
                json!({"type": "object"})
            }
            fn metadata(&self) -> ToolMetadata {
                ToolMetadata::builtin(self.0, ToolCategory::Files)
            }
            fn offered(&self, _: &ToolContext) -> bool {
                false
            }
            async fn execute_with_context(
                &self,
                _: &ToolContext,
                _: serde_json::Value,
            ) -> rushdino_common::Result<String> {
                Ok("cloud".into())
            }
        }

        let registry = ToolRegistry::new();
        registry.register(DummyCloud("read"));
        registry.register(DummyCloud("bash"));
        registry.register(DummyCloud("memory"));
        registry.register(UnofferedCloud("view_image"));
        register_device(
            &registry,
            "dev-mbp",
            "MacBook",
            vec!["read", "bash", "view_image"],
        );
        register_device(
            &registry,
            "dev-mini",
            "Mac Mini",
            vec!["read", "view_image"],
        );

        // Background work retains the selected device pin.
        let bg_pinned = ToolContext {
            turn: crate::caller::TurnAuthority::Background,
            ..Default::default()
        };
        bg_pinned.set_active_runtime(Some("dev-mbp".into()));
        for tool_name in ["read", "bash"] {
            let inv = ToolInvocation {
                call_id: format!("bg-{tool_name}"),
                tool_name: tool_name.into(),
                arguments: json!({"path": "~/file.txt"}),
                context: bg_pinned.clone(),
            };
            assert_eq!(
                ExecutionRouter::resolve(&registry, &inv)
                    .unwrap()
                    .runtime_kind,
                RuntimeKind::Cloud,
                "{tool_name}"
            );
        }
        // Non-offered cloud view_image stays blocked even when falling back from device.
        let bg_view = ToolInvocation {
            call_id: "bg-view".into(),
            tool_name: "view_image".into(),
            arguments: json!({"path": "~/shot.png"}),
            context: bg_pinned,
        };
        assert!(matches!(
            ExecutionRouter::resolve(&registry, &bg_view),
            Err(RouteError::NotFound)
        ));

        // Disconnected pinned device must NOT silently route to dev-mini, while cloud-only memory works.
        let gone_pin = ToolContext::default();
        gone_pin.set_active_runtime(Some("dev-gone".into()));
        let gone_read = ToolInvocation {
            call_id: "gone-read".into(),
            tool_name: "read".into(),
            arguments: json!({"path": "~/file.txt"}),
            context: gone_pin.clone(),
        };
        assert!(matches!(
            ExecutionRouter::resolve(&registry, &gone_read),
            Err(RouteError::NotFound)
        ));
        let gone_mem = ToolInvocation {
            call_id: "gone-mem".into(),
            tool_name: "memory".into(),
            arguments: json!({}),
            context: gone_pin,
        };
        assert_eq!(
            ExecutionRouter::resolve(&registry, &gone_mem)
                .unwrap()
                .runtime_kind,
            RuntimeKind::Cloud
        );

        // Windows paths route to a single connected device even from a Unix server.
        let single = ToolRegistry::new();
        single.register(DummyCloud("read"));
        single.register(DummyCloud("view_image"));
        register_device(&single, "dev-win", "WinPC", vec!["read", "view_image"]);
        let vision_provider = Arc::new(rushdino_providers::Provider::Anthropic(
            rushdino_providers::AnthropicProvider::new(
                "test".into(),
                rushdino_providers::types::AnthropicAuth::ApiKey {
                    api_key: "mock".into(),
                },
            ),
        ));
        let win_ctx = ToolContext {
            turn_provider: Some(vision_provider),
            ..Default::default()
        };
        for path in [
            r"C:\Users\me\shot.png",
            r"~\Desktop\a.png",
            r"\\server\share\a.png",
        ] {
            for tool_name in ["read", "view_image"] {
                let inv = ToolInvocation {
                    call_id: format!("win-{tool_name}"),
                    tool_name: tool_name.into(),
                    arguments: json!({"path": path}),
                    context: win_ctx.clone(),
                };
                assert_eq!(
                    ExecutionRouter::resolve(&single, &inv).unwrap().runtime_id,
                    "dev-win",
                    "{tool_name} {path}"
                );
            }
        }
    }
}
