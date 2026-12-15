use super::*;

pub(super) async fn permitted(pool: &SqlitePool, space: &str, id: &str) -> Result<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM context_hub_sources s JOIN space_files f ON f.conversation_id=s.conversation_id WHERE s.ready=1 AND s.id=? AND f.space_id=?)")
        .bind(id).bind(space).fetch_one(pool).await?)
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
