use super::*;
use std::io::Read;

pub(super) async fn permitted(pool: &SqlitePool, space: &str, id: &str) -> Result<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM context_hub_sources s JOIN space_files f ON f.conversation_id=s.conversation_id WHERE s.ready=1 AND s.id=? AND f.space_id=?)")
        .bind(id).bind(space).fetch_one(pool).await?)
}

fn relative(page: &str, target: &str) -> String {
    let mut from: Vec<_> = page.split('/').collect();
    from.pop();
    let to: Vec<_> = target.split('/').collect();
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    format!(
        "{}{}",
        "../".repeat(from.len() - common),
        to[common..].join("/")
    )
}
pub(super) fn resolve(page: &str, resource: &str) -> Option<String> {
    if resource.starts_with("//") || resource.contains([':', '\\', '?', '#', '%']) {
        return None;
    }
    let mut parts: Vec<_> = page.split('/').collect();
    parts.pop();
    if resource.starts_with('/') {
        parts.clear();
    }
    for part in resource.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p),
        }
    }
    let resolved = parts.join("/");
    archive::path_ok(&resolved).then_some(resolved)
}
fn omit(page: &str, files: &mut Files, manifest: &mut Manifest) -> Result<String> {
    manifest.omitted += 1;
    let target = "references/omitted.txt";
    add(
        files,
        target,
        b"This source was not included in this offline release.\n".to_vec(),
    )?;
    Ok(relative(page, target))
}
async fn immutable(
    pool: &SqlitePool,
    space: &str,
    id: &str,
    files: &mut Files,
    m: &mut Manifest,
) -> Result<Option<String>> {
    if !permitted(pool, space, id).await? {
        return Ok(None);
    }
    let src = crate::context_hub::metadata(pool, id).await?;
    let ext = std::path::Path::new(&src.name)
        .extension()
        .and_then(|s| s.to_str())
        .filter(|s| s.len() <= 12 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
        .unwrap_or("bin");
    let path = format!("references/{id}.{ext}");
    if !files.contains_key(&path) {
        let available = MAX_BYTES - files.values().map(Vec::len).sum::<usize>();
        if src.size > available as u64 {
            return Err(invalid("source exceeds the offline bundle limit"));
        }
        let mut bytes = Vec::with_capacity(src.size as usize);
        while (bytes.len() as u64) < src.size {
            bytes.extend(
                crate::context_hub::read_range(
                    pool,
                    &src,
                    bytes.len() as u64,
                    crate::context_hub::PIECE_MAX,
                )
                .await?,
            );
        }
        if sha256_hex(&bytes) != src.sha256 {
            return Err(invalid("source checksum mismatch"));
        }
        add(files, &path, bytes)?;
    }
    m.source_ids.insert(id.into());
    Ok(Some(path))
}
pub(super) async fn portable(
    store: &SpaceStore,
    pool: &SqlitePool,
    space: &str,
    page: &knowledge::KnowledgePage,
    files: &mut Files,
    m: &mut Manifest,
) -> Result<String> {
    let mut text = page.content.clone();
    let original = text.clone();
    for (offset, _) in original.match_indices("rushdino://source/") {
        let tail = &original[offset + 18..];
        let id = tail
            .split(|c: char| !c.is_ascii_hexdigit())
            .next()
            .unwrap_or_default();
        if id.len() != 64 {
            return Err(invalid("malformed source reference"));
        }
        let url = format!("rushdino://source/{id}");
        if !text.contains(&url) {
            continue;
        }
        let dest = match immutable(pool, space, id, files, m).await? {
            Some(path) => relative(&page.path, &path),
            None => omit(&page.path, files, m)?,
        };
        text = text.replace(&url, &dest);
    }
    let pinned_prefix = "rushdino://knowledge/";
    for (offset, _) in original.match_indices(pinned_prefix) {
        let url = original[offset..]
            .split(|c: char| c.is_whitespace() || matches!(c, ')' | '>' | '"' | '\'' | ']'))
            .next()
            .unwrap_or_default();
        if !text.contains(url) {
            continue;
        }
        let parsed = url::Url::parse(url).map_err(invalid)?;
        let (peer, revision) = parsed
            .path()
            .trim_start_matches('/')
            .split_once('/')
            .ok_or_else(|| invalid("malformed Knowledge revision link"))?;
        let target = parsed
            .query_pairs()
            .find(|(k, _)| k == "path")
            .map(|(_, v)| v.into_owned());
        let dest = if let Some(target) =
            target.filter(|p| peer == space && m.pages.get(p).is_some_and(|r| r == revision))
        {
            relative(&page.path, &target)
        } else {
            omit(&page.path, files, m)?
        };
        text = text.replace(url, &dest);
    }
    let metadata = frontmatter(&original)?;
    let mut paths = BTreeSet::new();
    for source in metadata
        .get("sources")
        .and_then(|s| s.as_sequence())
        .into_iter()
        .flatten()
    {
        let Some(resource) = source.get("resource").and_then(|s| s.as_str()) else {
            continue;
        };
        if resource.contains("://") || !paths.insert(resource.to_owned()) {
            continue;
        }
        let Some(target) = resolve(&page.path, resource) else {
            return Err(invalid("unsafe relative source in OKF metadata"));
        };
        if m.pages.contains_key(&target) {
            continue;
        }
        let expected = source.get("x-rushdino-sha256").and_then(|s| s.as_str());
        let data = match store.open_raw(space, &target).await {
            Ok((file, size)) => {
                if size > MAX_BYTES as u64 {
                    return Err(invalid("source exceeds offline bundle size limit"));
                }
                let bytes = tokio::task::spawn_blocking(move || {
                    let mut b = Vec::new();
                    file.take(MAX_BYTES as u64 + 1)
                        .read_to_end(&mut b)
                        .map(|_| b)
                })
                .await
                .map_err(invalid)??;
                if expected.is_some_and(|s| s == sha256_hex(&bytes)) {
                    Some(bytes)
                } else {
                    None
                }
            }
            Err(AppError::NotFound(_) | AppError::Validation(_) | AppError::Io(_)) => None,
            Err(e) => return Err(e),
        };
        if let Some(bytes) = data {
            add(files, &target, bytes)?;
        } else {
            let dest = omit(&page.path, files, m)?;
            text = text.replace(resource, &dest);
        }
    }
    Ok(text)
}
