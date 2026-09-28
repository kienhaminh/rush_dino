use super::{error, remote_error};
use rushdino_common::Result;
use serde_json::Value;
use std::path::Path;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::ChildStdout,
};

pub(super) struct Image {
    pub conversation: String,
    pub name: String,
}

pub(super) async fn read(stdout: ChildStdout, workspace: &Path) -> Result<Image> {
    let mut reader = BufReader::new(stdout);
    let mut conversation = None;
    let mut generation: Option<(u64, String, bool)> = None;
    let mut total = 0;
    loop {
        let mut bytes = Vec::new();
        loop {
            let available = reader
                .fill_buf()
                .await
                .map_err(|_| error("could not read its event stream"))?;
            if available.is_empty() {
                return Err(error(if generation.is_some() {
                    "lost its event stream during image generation; outcome unknown"
                } else {
                    "ended without a completed image"
                }));
            }
            let n = available
                .iter()
                .position(|b| *b == b'\n')
                .map_or(available.len(), |i| i + 1);
            if bytes.len() + n > 1024 * 1024 || total + n > 8 * 1024 * 1024 {
                return Err(error("returned an oversized event stream"));
            }
            let done = available[n - 1] == b'\n';
            bytes.extend_from_slice(&available[..n]);
            total += n;
            reader.consume(n);
            if done {
                break;
            }
        }
        let event: Value = serde_json::from_slice(&bytes)
            .map_err(|_| error("returned an invalid event stream"))?;
        match event["event"].as_str() {
            Some("init") => {
                let id = event["conversation_id"]
                    .as_str()
                    .ok_or_else(|| error("returned an invalid conversation"))?;
                let parsed = uuid::Uuid::parse_str(id)
                    .map_err(|_| error("returned an invalid conversation"))?;
                if conversation.is_some()
                    || parsed.to_string() != id
                    || event["init"]["agent"] != "rushdino-image"
                    || event["init"]["permission_mode"] != "strict"
                    || event["init"]["cwd"].as_str().map(Path::new) != Some(workspace)
                {
                    return Err(error("returned an unexpected conversation"));
                }
                conversation = Some(id.to_owned());
            }
            Some("step_update") => {
                let step = &event["step_update"];
                if conversation.is_none()
                    || step["conversation_id"].as_str() != conversation.as_deref()
                {
                    return Err(error("returned an unexpected conversation"));
                }
                if step["step_type"] != "tool" {
                    continue;
                }
                if step["tool_name"] != "generate_image"
                    || step["tool_info"]["name"] != "generate_image"
                {
                    return Err(error("requested a tool other than generate_image"));
                }
                let parameters = &step["tool_info"]["parameters"];
                let name = parameters["ImageName"]
                    .as_str()
                    .filter(|v| {
                        !v.is_empty()
                            && v.len() <= 64
                            && v.bytes()
                                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
                    })
                    .ok_or_else(|| error("returned an invalid image name"))?;
                if parameters.get("ImagePaths").is_some() {
                    return Err(error("requested input files instead of image generation"));
                }
                let index = step["step_index"]
                    .as_u64()
                    .ok_or_else(|| error("returned an invalid image step"))?;
                if let Some(message) = step["tool_info"]["error"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                {
                    if generation.as_ref().is_some_and(|(_, _, done)| *done) {
                        return Err(error(
                            "failed after completing image generation; request not repeated",
                        ));
                    }
                    return Err(remote_error(message));
                }
                match (step["state"].as_str(), &mut generation) {
                    (Some("ACTIVE"), None) => generation = Some((index, name.to_owned(), false)),
                    (Some("ACTIVE"), Some((previous, previous_name, false)))
                        if index == *previous && name == previous_name => {}
                    (Some("DONE"), Some((previous, previous_name, done)))
                        if index == *previous && name == previous_name && !*done =>
                    {
                        *done = true
                    }
                    _ => return Err(error("returned duplicate or incomplete image generations")),
                }
            }
            Some("result") => {
                let result = &event["result"];
                if conversation.is_none()
                    || result["conversation_id"].as_str() != conversation.as_deref()
                {
                    return Err(error("returned an unexpected conversation"));
                }
                if result["status"] != "SUCCESS" {
                    if generation.as_ref().is_some_and(|(_, _, done)| *done) {
                        return Err(error(
                            "failed after completing image generation; request not repeated",
                        ));
                    }
                    let message = ["error", "message", "response"]
                        .iter()
                        .filter_map(|key| result.get(key))
                        .map(Value::to_string)
                        .collect::<Vec<_>>()
                        .join(" ");
                    return Err(remote_error(&message));
                }
                let (_, name, true) =
                    generation.ok_or_else(|| error("returned no completed image generation"))?
                else {
                    return Err(error("returned no completed image generation"));
                };
                return Ok(Image {
                    conversation: conversation.unwrap(),
                    name,
                });
            }
            _ => return Err(error("returned an unsupported event stream")),
        }
    }
}
