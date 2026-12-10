use crate::AppState;
/// Operational counts are derived from receipts and durable queues. This path does not call a model.
pub(crate) async fn status(state: &AppState) -> rushdino_common::Result<serde_json::Value> {
    let data:String=sqlx::query_scalar("SELECT json_object(
        'readySources',(SELECT count(*) FROM context_hub_sources WHERE ready),
        'storedSourceBytes',(SELECT coalesce(sum(written),0) FROM context_hub_sources),
        'checksumResets',(SELECT coalesce(sum(generation),0) FROM context_hub_sources),
        'sourceToolReads',(SELECT count(*) FROM tool_invocations WHERE tool_name='context_source' AND status='succeeded'),
        'failedSourceToolReads',(SELECT count(*) FROM tool_invocations WHERE tool_name='context_source' AND status IN ('failed','blocked')),
        'handoffWakeSnapshots',(SELECT count(*) FROM context_handoff_snapshots),
        'activeKnowledgeReleases',(SELECT count(*) FROM knowledge_active_releases),
        'pendingUploads',(SELECT count(*) FROM context_hub_sources WHERE NOT ready),
        'versionedResults',(SELECT count(*) FROM context_result_receipts),
        'legacyResults',(SELECT count(*) FROM space_results r WHERE NOT EXISTS(SELECT 1 FROM context_result_receipts v WHERE v.result_id=r.id)),
        'handoffs',(SELECT count(*) FROM context_handoffs),
        'knowledgeRevisions',(SELECT count(*) FROM knowledge_revisions),
        'knowledgeReleases',(SELECT count(*) FROM knowledge_releases),
        'pendingPromotions',(SELECT count(*) FROM context_promotions WHERE status='pending'),
        'activeSourceGrants',(SELECT count(*) FROM context_handoff_source_grants WHERE revoked_at IS NULL),
        'activePolicies',(SELECT count(*) FROM context_policy_bindings WHERE revoked_at IS NULL))")
        .fetch_one(state.pool().as_ref()).await?;
    serde_json::from_str(&data).map_err(|e| rushdino_common::AppError::Agent(e.to_string()))
}
