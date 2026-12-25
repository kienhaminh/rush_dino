use super::{ImageGenerator, ImageRequest};
use serde_json::json;
use tempfile::tempdir;

#[tokio::test]
async fn rejects_invalid_inputs() {
    let cases = [
        (
            None,
            json!({"prompt": "a cat", "name": "test_cat"}),
            "GEMINI_API_KEY missing",
        ),
        (
            Some("   "),
            json!({"prompt": "a cat", "name": "test_cat"}),
            "GEMINI_API_KEY missing",
        ),
        (
            Some("fake-key"),
            json!({"prompt": "x", "name": "foo/bar"}),
            "invalid name",
        ),
        (
            Some("fake-key"),
            json!({"prompt": "x", "name": "../etc/passwd"}),
            "invalid name",
        ),
        (
            Some("fake-key"),
            json!({"prompt": "x", "name": "test_img", "resolution": "8K"}),
            "invalid resolution",
        ),
        (
            Some("fake-key"),
            json!({"prompt": "x", "name": "test_img", "aspectRatio": "5:3"}),
            "invalid aspect_ratio",
        ),
        (
            Some("fake-key"),
            json!({"prompt": "x", "name": "test_img", "provider": "dalle"}),
            "invalid image provider",
        ),
    ];

    for (api_key, input, expected_error) in cases {
        let dir = tempdir().unwrap();
        let images = ImageGenerator::new(api_key.map(str::to_owned), dir.path().to_path_buf());
        let request: ImageRequest = serde_json::from_value(input).unwrap();
        let err = images.generate(request, None).await.unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains(expected_error),
            "expected {expected_error:?}, got: {msg}"
        );
    }
}

#[derive(Clone)]
enum SaveAction {
    None,
    Retire(sqlx::SqlitePool, String),
    #[cfg(unix)]
    Replace(std::path::PathBuf, std::path::PathBuf),
}

struct ImageBroker(SaveAction);

#[async_trait::async_trait]
impl crate::system_broker::ImageGenerator for ImageBroker {
    async fn codex_image_available(&self) -> rushdino_common::Result<bool> {
        Ok(true)
    }
    async fn generate_codex_image(
        &self,
        _: crate::system_broker::ImageGenerationRequest,
    ) -> rushdino_common::Result<Vec<u8>> {
        match &self.0 {
            SaveAction::None => {}
            SaveAction::Retire(pool, mission) => {
                crate::space_binding::retire(pool, mission).await?
            }
            #[cfg(unix)]
            SaveAction::Replace(root, elsewhere) => {
                std::fs::rename(root, root.with_extension("moved"))?;
                std::os::unix::fs::symlink(elsewhere, root)?;
            }
        }
        Ok(base64::Engine::decode(&base64::engine::general_purpose::STANDARD, "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jYZkAAAAASUVORK5CYII=").unwrap())
    }
    async fn generate_antigravity_image(
        &self,
        request: crate::system_broker::ImageGenerationRequest,
    ) -> rushdino_common::Result<Vec<u8>> {
        self.generate_codex_image(request).await
    }
}

fn image_request(provider: &str) -> ImageRequest {
    serde_json::from_value(json!({"prompt":"a cat", "name":"cat", "provider":provider})).unwrap()
}

#[tokio::test]
async fn fenced_calls_save_in_space_and_unfenced_calls_keep_default() {
    use crate::caller::Caller;
    use std::sync::Arc;
    let dir = tempdir().unwrap();
    let root = dir.path().join("space");
    std::fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let images = ImageGenerator::new(None, dir.path().join("images"))
        .with_image_broker(Arc::new(ImageBroker(SaveAction::None)));
    for (depth, provider) in [(0, "codex"), (2, "antigravity")] {
        let caller = Caller {
            actor: "bot".into(),
            workspace: Some(root.display().to_string()),
            workspace_fenced: true,
            mission_id: Some("image-space-test".into()),
            depth,
            ..Default::default()
        };
        let image = images
            .generate(image_request(provider), Some(&caller))
            .await
            .unwrap();
        assert_eq!(image.path.parent(), Some(root.as_path()));
        assert!(std::fs::read(image.path)
            .unwrap()
            .starts_with(b"\x89PNG\r\n\x1a\n"));
    }
    let image = images.generate(image_request("codex"), None).await.unwrap();
    assert_eq!(
        image.path.parent(),
        Some(dir.path().join("images").as_path())
    );
}

#[tokio::test]
async fn retired_or_replaced_space_does_not_receive_image() {
    use crate::caller::Caller;
    use std::sync::Arc;
    let dir = tempdir().unwrap();
    let root = dir.path().join("space");
    std::fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let mission = format!("image-retire-{}", uuid::Uuid::new_v4());
    let caller = Caller {
        actor: "bot".into(),
        workspace: Some(root.display().to_string()),
        workspace_fenced: true,
        mission_id: Some(mission.clone()),
        ..Default::default()
    };
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let images = ImageGenerator::new(None, dir.path().join("images"))
        .with_image_broker(Arc::new(ImageBroker(SaveAction::Retire(pool, mission))));
    assert!(images
        .generate(image_request("codex"), Some(&caller))
        .await
        .is_err());
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
    assert!(!dir.path().join("images").exists());

    #[cfg(unix)]
    {
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        let images =
            ImageGenerator::new(None, dir.path().join("images")).with_image_broker(Arc::new(
                ImageBroker(SaveAction::Replace(root.clone(), elsewhere.clone())),
            ));
        let caller = Caller {
            mission_id: Some("image-replace-test".into()),
            ..caller
        };
        assert!(images
            .generate(image_request("codex"), Some(&caller))
            .await
            .is_err());
        assert_eq!(std::fs::read_dir(elsewhere).unwrap().count(), 0);
        assert_eq!(
            std::fs::read_dir(root.with_extension("moved"))
                .unwrap()
                .count(),
            0
        );
    }
}

#[test]
fn image_save_does_not_replace_existing_file() {
    let dir = tempdir().unwrap();
    let destination = super::ImageDestination::new(dir.path(), None, None).unwrap();
    let path = dir.path().join("existing.png");
    std::fs::write(&path, b"original").unwrap();
    assert!(destination
        .save_new("existing.png", b"replacement")
        .is_err());
    assert_eq!(std::fs::read(path).unwrap(), b"original");
}

#[tokio::test]
async fn tool_routes_delegated_space_context_and_refuses_background() {
    use crate::{
        caller::TurnAuthority,
        runtime_context::ToolExecutionContext,
        tool_contract::TypedTool,
        tools::generate_image::{GenerateImageArgs, GenerateImageTool},
    };
    use std::sync::Arc;
    let dir = tempdir().unwrap();
    let space = dir.path().join("space");
    std::fs::create_dir(&space).unwrap();
    let space = space.canonicalize().unwrap();
    let tool = GenerateImageTool::new(Arc::new(
        ImageGenerator::new(None, dir.path().join("images"))
            .with_image_broker(Arc::new(ImageBroker(SaveAction::None))),
    ));
    let args = || {
        serde_json::from_value::<GenerateImageArgs>(
            json!({"prompt":"cat", "name":"cat", "provider":"codex"}),
        )
        .unwrap()
    };
    let mut ctx = ToolExecutionContext {
        actor_id: "delegate".into(),
        delegation_depth: 1,
        workspace_override: Some(space.clone()),
        space_binding: crate::space_binding::SpaceBinding::legacy_pinned(
            "image-tool-test",
            space.clone(),
        ),
        mission_id: Some("image-tool-test".into()),
        ..Default::default()
    };
    let output = tool.call(&ctx, args()).await.unwrap();
    let path = std::path::Path::new(output["path"].as_str().unwrap());
    assert_eq!(path.parent(), Some(space.as_path()));
    assert!(path.exists());
    ctx.turn = TurnAuthority::Background;
    assert!(tool.call(&ctx, args()).await.is_err());
    ctx.turn = TurnAuthority::Agent;
    ctx.conversation_id = Some(crate::channel_turn::channel_conversation_id("external"));
    assert!(tool.call(&ctx, args()).await.is_err());
    assert_eq!(std::fs::read_dir(&space).unwrap().count(), 1);
    ctx.conversation_id = None;
    ctx.workspace_override = None;
    assert!(tool.call(&ctx, args()).await.is_err());
    assert!(!dir.path().join("images").exists());
}

#[tokio::test]
async fn channel_images_are_saved_in_the_speaking_bots_workspace() {
    use crate::caller::Caller;
    use std::sync::Arc;
    let dir = tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let main_work = home.join("work");
    let bot_work = home.join("agents/alice/workspace");
    std::fs::create_dir_all(&main_work).unwrap();
    std::fs::create_dir_all(&bot_work).unwrap();
    let images = ImageGenerator::new(None, home.join("documents/images"))
        .with_runtime_home(home.clone())
        .with_image_broker(Arc::new(ImageBroker(SaveAction::None)));
    for (actor, workspace, expected) in [
        ("main", None, &main_work),
        ("alice", Some(bot_work.display().to_string()), &bot_work),
    ] {
        let caller = Caller {
            actor: actor.into(),
            actor_is_main: actor == "main",
            workspace,
            root_conversation: Some("channel-shop".into()),
            ..Default::default()
        };
        let image = images
            .generate(image_request("codex"), Some(&caller))
            .await
            .unwrap();
        assert_eq!(image.path.parent(), Some(expected.as_path()));
        assert!(std::fs::read(image.path).unwrap().starts_with(b"\x89PNG"));
    }
    let wrong_workspace = Caller {
        actor: "alice".into(),
        workspace: Some(main_work.display().to_string()),
        root_conversation: Some("channel-shop".into()),
        ..Default::default()
    };
    assert!(images
        .generate(image_request("codex"), Some(&wrong_workspace))
        .await
        .is_err());
}

#[tokio::test]
async fn channel_image_tool_records_original_bytes_for_the_current_turn() {
    use crate::{
        images::GeneratedChannelImages, runtime_context::ToolExecutionContext,
        tool_contract::TypedTool, tools::generate_image::GenerateImageTool,
    };
    use sha2::{Digest, Sha256};
    use std::sync::Arc;
    let dir = tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let workspace = home.join("agents/alice/workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let tool = GenerateImageTool::new(Arc::new(
        ImageGenerator::new(None, home.join("images"))
            .with_runtime_home(home)
            .with_image_broker(Arc::new(ImageBroker(SaveAction::None))),
    ));
    let images = Arc::new(GeneratedChannelImages::default());
    let ctx = ToolExecutionContext {
        actor_id: "alice".into(),
        conversation_id: Some("channel-shop".into()),
        channel_receipt_id: Some("receipt".into()),
        workspace_override: Some(workspace),
        generated_channel_images: Some(images.clone()),
        ..Default::default()
    };
    let output = tool
        .call(
            &ctx,
            serde_json::from_value(json!({"prompt":"cat", "name":"cat", "provider":"codex"}))
                .unwrap(),
        )
        .await
        .unwrap();
    let path = std::path::Path::new(output["path"].as_str().unwrap());
    let expected: [u8; 32] = Sha256::digest(std::fs::read(path).unwrap()).into();
    assert_eq!(images.digest(path), Some(expected));
    assert!(output.get("digest").is_none());
}
