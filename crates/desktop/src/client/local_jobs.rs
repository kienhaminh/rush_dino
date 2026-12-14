//! Device jobs are bounded by both the server lease and the desktop folder grant.
use super::{local_disk, local_render, local_spaces};
use crate::client::{ApiClient, ApiError};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Job {
    #[serde(default = "check")]
    kind: String,
    id: String,
    path: String,
    local_id: String,
    size: u64,
    modified_at: String,
    lease_id: String,
    write: Option<TextWrite>,
}
#[derive(Deserialize, Clone)]
struct TextWrite {
    content: String,
    revision: Option<String>,
}

#[derive(Deserialize)]
struct Claim {
    job: Option<Job>,
}

fn check() -> String {
    "check".into()
}

impl Job {
    // The server may lose the completion response and reissue the same job.
    // Trust only a private receipt bound to this revision and the exact output inode.
    fn receipt_path(&self, api: &ApiClient, space: &str) -> std::path::PathBuf {
        local_spaces::directory().join(format!(
            "{}-{}",
            self.kind,
            api.local_scope(&format!("{space}/{}", self.id))
        ))
    }
    fn create_once(&self, root: &Path, receipt: &Path) -> Result<String, String> {
        use crate::models::spaces::NewFileKind;
        if self.size != 0 || !self.modified_at.is_empty() {
            return Err("Invalid create revision".into());
        }
        let (kind, suffix) = match self.local_id.as_str() {
            "file" => (Some(NewFileKind::File), None),
            "doc" => (Some(NewFileKind::Doc), Some(".md")),
            "song" => (Some(NewFileKind::Song), Some(".song")),
            "video" => (Some(NewFileKind::Video), Some(".rdvideo")),
            "canvas" => (Some(NewFileKind::Canvas), Some(".canvas")),
            "svg_frame" => (Some(NewFileKind::SvgFrame), Some(".svg")),
            "folder" => (None, None),
            _ => return Err("Invalid create template".into()),
        };
        let leaf = self.path.rsplit('/').next().unwrap_or("");
        if let Some(suffix) = suffix
            && (!leaf.to_ascii_lowercase().ends_with(suffix) || leaf.len() <= suffix.len())
        {
            return Err("Invalid create extension".into());
        }
        let signature = |output| json!({"template":self.local_id,"path":self.path,"output":output});
        if let Ok(output) = local_disk::inspect_created(root, &self.path) {
            let saved = std::fs::read(receipt)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
            return if saved == Some(signature(output)) {
                Ok(self.path.clone())
            } else {
                Err("Output already exists".into())
            };
        }
        if let Some(kind) = kind {
            local_disk::create_file(root, &self.path, kind)?;
        } else {
            local_disk::create_folder(root, &self.path)?;
        }
        let output = local_disk::inspect_created(root, &self.path)?;
        local_spaces::save(receipt, &signature(output)).map_err(|e| e.message)?;
        Ok(self.path.clone())
    }
    fn render_once(
        &self,
        api: &ApiClient,
        space: &str,
        root: &Path,
        cancel: &AtomicBool,
    ) -> Result<String, String> {
        let path = format!(
            "@local/Render-{}.mp4",
            uuid::Uuid::parse_str(&self.id).map_err(|_| "Bad job ID")?
        );
        let receipt = self.receipt_path(api, space);
        let signature = |output| json!({"project":self.local_id,"modified":self.modified_at,"size":self.size,"output":output});
        if let Ok(output) = local_disk::inspect(root, &path) {
            let saved = std::fs::read(receipt)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
            return if saved == Some(signature(output)) {
                Ok(path)
            } else {
                Err("Output already exists".into())
            };
        }
        let path = local_render::render(root, &self.path, &self.id, cancel)?;
        let output = local_disk::inspect(root, &path)?;
        local_spaces::save(&receipt, &signature(output)).map_err(|e| e.message)?;
        Ok(path)
    }
    fn matches(&self, api: &ApiClient, space: &str, root: &Path) -> bool {
        local_disk::inspect(root, &self.path).is_ok_and(|(id, size, time)| {
            size == self.size
                && time == self.modified_at
                && api
                    .stable_id(space, &id)
                    .is_ok_and(|id| id == self.local_id)
        })
    }
}

struct CancelOnDrop(Arc<AtomicBool>);
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}
impl ApiClient {
    pub async fn cancel_local_check(&self, id: &str, job: &str) -> Result<Value, ApiError> {
        self.post_json(
            &format!("/api/spaces/{}/local-jobs", Self::path_segment(id)),
            Some(&json!({"action":"cancel","jobId":job})),
        )
        .await
    }

    pub(super) async fn poll_local_jobs(&self, space: &str, token: &str) -> Result<(), ApiError> {
        let root = self.local_space_root(space)?;
        let route = format!("/api/spaces/{}/local-jobs", Self::path_segment(space));
        let revoked = self.cancellation(space);
        for _ in 0..16 {
            if revoked.load(Ordering::Acquire) {
                break;
            }
            if !self.local_access(space, token) {
                break;
            }
            let request =
                json!({"action":"claim","token":token,"botAccess":true,"supportsCreate":true});
            let claim: Claim = self.post_json(&route, Some(&request)).await?;
            let Some(job) = claim.job else { break };
            let content = job.kind != "check";
            if !self.local_access(space, token) {
                break;
            }
            if revoked.load(Ordering::Acquire) || self.local_space_root(space)? != root {
                break;
            }
            let lease =
                json!({"action":"renew","token":token,"jobId":job.id,"leaseId":job.lease_id});
            let mut receipt = if job.kind == "create" {
                // A successful renewal establishes that this job is still authorized before disk mutation.
                let _: Value = self.post_json(&route, Some(&lease)).await?;
                if revoked.load(Ordering::Acquire)
                    || !self.local_access(space, token)
                    || self.local_space_root(space)? != root
                {
                    break;
                }
                if job.local_id.starts_with("write:") {
                    match job.write.clone() {
                        Some(write)
                            if write.content.len() <= 1024 * 1024
                                && !job.path.to_ascii_lowercase().ends_with(".rdvideo") =>
                        {
                            let saved = if write.revision.is_some() {
                                self.save_local(space, &job.path, write.content, write.revision)
                                    .await
                                    .map(|_| ())
                            } else {
                                let path = job.path.clone();
                                self.disk(space, true, move |dir| {
                                    local_disk::create_bytes(dir, &path, &write.content).map(|_| ())
                                })
                                .await
                            };
                            if saved.is_ok() {
                                job.path.clone()
                            } else {
                                "failed".into()
                            }
                        }
                        _ => "failed".into(),
                    }
                } else {
                    let receipt_path = job.receipt_path(self, space);
                    let (task, api, id, token, expected, cancel) = (
                        job.clone(),
                        self.clone(),
                        space.to_owned(),
                        token.to_owned(),
                        root.clone(),
                        revoked.clone(),
                    );
                    match self
                        .disk(space, true, move |current| {
                            if cancel.load(Ordering::Acquire)
                                || current != expected
                                || !api.local_access(&id, &token)
                            {
                                return Err("Local access changed".into());
                            }
                            task.create_once(current, &receipt_path)
                        })
                        .await
                    {
                        Ok(path) => path,
                        Err(_) => "failed".into(),
                    }
                }
            } else if !job.matches(self, space, &root) {
                if local_disk::inspect(&root, &job.path).is_ok() {
                    "changed".to_owned()
                } else {
                    "unavailable".to_owned()
                }
            } else {
                match job.kind.as_str() {
                    "check" => "available".to_string(),
                    "read" => {
                        let (dir, path) = (root.clone(), job.path.clone());
                        match tokio::task::spawn_blocking(move || {
                            local_disk::read_for_bot(&dir, &path)
                        })
                        .await
                        {
                            Ok(Ok(text)) => format!("text:{text}"),
                            _ => "failed".into(),
                        }
                    }
                    "render" => {
                        let (dir, task, api, id) =
                            (root.clone(), job.clone(), self.clone(), space.to_owned());
                        let stop = CancelOnDrop(Arc::default());
                        self.track_render(space, &stop.0);
                        if revoked.load(Ordering::Acquire) {
                            return Ok(());
                        }
                        let cancel = stop.0.clone();
                        let mut work = tokio::task::spawn_blocking(move || {
                            task.render_once(&api, &id, &dir, &cancel)
                        });
                        let mut renew = tokio::time::interval(Duration::from_secs(3));
                        renew.tick().await;
                        loop {
                            tokio::select! {
                                result=&mut work=>break match result {
                                    Ok(Ok(path))=>{self.refresh_local(space);path}
                                    _=>"failed".into(),
                                },
                                _=renew.tick()=>{
                                    if revoked.load(Ordering::Acquire) || !self.local_access(space, token){return Ok(());}
                                    let _:Value=self.post_json(&route,Some(&lease)).await?;
                                }
                            }
                        }
                    }
                    _ => break,
                }
            };
            if content {
                if revoked.load(Ordering::Acquire) || !self.local_access(space, token) {
                    break;
                }
                if job.kind != "create" && !job.matches(self, space, &root) {
                    receipt = "changed".into();
                }
                // Revalidate cancellation before transmitting any text.
                let _: Value = self.post_json(&route, Some(&lease)).await?;
                if revoked.load(Ordering::Acquire) || !self.local_access(space, token) {
                    break;
                }
            }
            let mut completion = lease;
            completion["action"] = json!("complete");
            completion["result"] = json!(receipt);
            let _: Value = self.post_json(&route, Some(&completion)).await?;
            if matches!(job.kind.as_str(), "render" | "create") {
                let _ = std::fs::remove_file(job.receipt_path(self, space));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_job(path: &str, template: &str) -> Job {
        Job {
            kind: "create".into(),
            id: uuid::Uuid::new_v4().to_string(),
            path: path.into(),
            local_id: template.into(),
            size: 0,
            modified_at: String::new(),
            lease_id: "lease".into(),
            write: None,
        }
    }

    #[test]
    fn create_templates_are_exclusive_and_retries_require_receipt() {
        let root = tempfile::tempdir().unwrap();
        let root_path = root.path().canonicalize().unwrap();
        std::fs::create_dir(root.path().join("nested")).unwrap();
        for (template, path) in [
            ("song", "@local/nested/Test.song"),
            ("video", "@local/Test.rdvideo"),
            ("canvas", "@local/Test.canvas"),
            ("svg_frame", "@local/Test.svg"),
            ("folder", "@local/Folder"),
        ] {
            let job = create_job(path, template);
            let receipt = local_spaces::directory().join(format!("test-{}", job.id));
            assert_eq!(job.create_once(&root_path, &receipt).unwrap(), path);
            assert_eq!(job.create_once(&root_path, &receipt).unwrap(), path);
            if template == "song" {
                std::fs::write(root.path().join("nested/Test.song"), "owner edit").unwrap();
                assert!(job.create_once(&root_path, &receipt).is_err());
                assert_eq!(
                    std::fs::read_to_string(root.path().join("nested/Test.song")).unwrap(),
                    "owner edit"
                );
            }
            std::fs::remove_file(&receipt).unwrap();
            assert!(job.create_once(&root_path, &receipt).is_err());
        }
    }

    #[test]
    fn create_rejects_invalid_paths_templates_and_revisions() {
        let root = tempfile::tempdir().unwrap();
        let root_path = root.path().canonicalize().unwrap();
        let receipt = local_spaces::directory().join("unused-create-test");
        for (path, template) in [
            ("@local/../escape.song", "song"),
            ("@local/.hidden.song", "song"),
            ("@local/missing/Test.song", "song"),
            ("@local/Test.txt", "song"),
            ("@local/Test.song", "unknown"),
            ("@local", "folder"),
        ] {
            assert!(
                create_job(path, template)
                    .create_once(&root_path, &receipt)
                    .is_err(),
                "{path}"
            );
        }
        let mut job = create_job("@local/Test.song", "song");
        job.size = 1;
        assert!(job.create_once(&root_path, &receipt).is_err());
        assert!(!root.path().join("Test.song").exists());
    }
}
