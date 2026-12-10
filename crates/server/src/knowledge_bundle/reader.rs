//! Resolve a historical page's relative links against its release or a declared source digest.
use super::*;
use axum::extract::Query;
use std::io::Read;

#[derive(Deserialize)]
pub struct Link {
    path: String,
    revision: String,
    target: String,
    release: Option<String>,
}

pub async fn reference(
    State(state): State<AppState>,
    Path(space): Path<String>,
    Query(link): Query<Link>,
) -> Result<Json<Value>> {
    let pool = state.pool();
    let store = state.space_store();
    let page = knowledge::open(&store, &pool, &space, &link.path, Some(&link.revision)).await?;
    let target = link.target.as_str();
    if !archive::path_ok(target) {
        return Err(invalid("invalid reference path"));
    }
    let metadata = frontmatter(&page.content)?;
    let expected = metadata
        .get("sources")
        .and_then(|s| s.as_sequence())
        .into_iter()
        .flatten()
        .find_map(|entry| {
            let name = entry.get("resource")?.as_str()?;
            (references::resolve(&page.path, name).as_deref() == Some(target))
                .then(|| entry.get("x-rushdino-sha256")?.as_str())
                .flatten()
        });
    let rows=sqlx::query("SELECT id,manifest FROM knowledge_releases WHERE space_id=? AND (? IS NULL OR id=?) ORDER BY created_at DESC,rowid DESC")
        .bind(&space).bind(&link.release).bind(&link.release).fetch_all(pool.as_ref()).await?;
    let mut selected: Option<(String, String, bool)> = None;
    for row in rows {
        let manifest: Manifest = serde_json::from_str(row.get("manifest")).map_err(invalid)?;
        if manifest.pages.get(&page.path) != Some(&page.revision) {
            continue;
        }
        let is_page = manifest.pages.contains_key(target);
        let Some(hash) = manifest
            .pages
            .get(target)
            .or_else(|| manifest.files.get(target))
        else {
            continue;
        };
        if expected.is_some_and(|value| value != hash) {
            continue;
        }
        authorize(&state, &space, &manifest).await?;
        if let Some((_, prev, _)) = &selected {
            if prev != hash {
                return Err(AppError::Conflict(
                    "This link has several historical versions. Choose its release in Knowledge."
                        .into(),
                ));
            }
        } else {
            selected = Some((row.get("id"), hash.clone(), is_page));
        }
    }
    if link.release.is_some() && selected.is_none() {
        return Err(AppError::NotFound("Reference in this release".into()));
    }
    if let Some((release, hash, true)) = &selected {
        let other = knowledge::open(&store, &pool, &space, target, Some(hash)).await?;
        return Ok(Json(
            json!({"url":other.url,"release":release,"path":other.path,"revision":other.revision}),
        ));
    }
    let unavailable = || {
        AppError::NotFound("The cited file version is unavailable. Open the working document to follow its current links.".into())
    };
    let owner = format!("okf-resource:{space}");
    let name = target.rsplit('/').next().unwrap_or(target);
    if let Some(hash) = selected
        .as_ref()
        .map(|(_, hash, _)| hash.as_str())
        .or(expected)
    {
        let captured:Option<String> = sqlx::query_scalar("SELECT id FROM context_hub_sources WHERE conversation_id=? AND name=? AND sha256=? AND ready=1 LIMIT 1")
            .bind(&owner).bind(name).bind(hash).fetch_optional(pool.as_ref()).await?;
        if let Some(id) = captured {
            return Ok(Json(json!({"url":format!("rushdino://source/{id}")})));
        }
    }
    let (digest, bytes) = if let Some((release, sha, _)) = selected {
        let archive: Vec<u8> =
            sqlx::query_scalar("SELECT archive FROM knowledge_releases WHERE space_id=? AND id=?")
                .bind(&space)
                .bind(&release)
                .fetch_one(pool.as_ref())
                .await?;
        let target = target.to_owned();
        let bytes = tokio::task::spawn_blocking(move || {
            if sha256_hex(&archive) != release {
                return Err(invalid("Knowledge release checksum mismatch"));
            }
            archive::unpack(&archive)?
                .remove(&target)
                .ok_or_else(|| invalid("missing release member"))
        })
        .await
        .map_err(invalid)??;
        (sha, bytes)
    } else {
        let digest = expected.ok_or_else(unavailable)?;
        let (file, size) = store.open_raw(&space, target).await?;
        if size > MAX_BYTES as u64 {
            return Err(invalid("reference exceeds offline bundle size limit"));
        }
        let bytes = tokio::task::spawn_blocking(move || {
            let mut bytes = Vec::new();
            file.take(MAX_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
                .map(|_| bytes)
        })
        .await
        .map_err(invalid)??;
        (digest.to_owned(), bytes)
    };
    if sha256_hex(&bytes) != digest {
        return Err(unavailable());
    }
    // Materialize verified bytes into the standard operator source viewer. An
    // outside bot has no implicit grant to this Space's offline resources.
    let mut source = crate::context_hub::start(
        &pool,
        crate::context_hub::StartRequest {
            conversation_id: owner,
            name: name.to_owned(),
            size: bytes.len() as u64,
            sha256: digest,
        },
    )
    .await?;
    for (n, chunk) in bytes.chunks(crate::context_hub::PIECE_MAX).enumerate() {
        let offset = n * crate::context_hub::PIECE_MAX;
        if source.written <= offset as u64 {
            source =
                crate::context_hub::write_piece(&pool, &source.id, offset as u64, chunk).await?;
        }
    }
    let source = crate::context_hub::finish(&pool, &source.id).await?;
    Ok(Json(
        json!({"url":format!("rushdino://source/{}",source.id)}),
    ))
}
