use chrono::Utc;
use rushdino_agent::{
    constants::{MEMORY_MAX_CONTENT_CHARS, MEMORY_MAX_TITLE_CHARS, MEMORY_SHARED_OWNER},
    memory::{
        MemoryItem, MemoryKind, MemoryQuery, MemoryStore, MemoryTier, MemoryUpdate, NewMemory,
        format_memory_block,
    },
};

#[tokio::test]
async fn saves_routes_rules_per_bot_and_separates_episodes_from_rules() {
    let store = MemoryStore::connect("sqlite::memory:").await.unwrap();

    let shared_rule = store
        .save(
            NewMemory::rule(
                MemoryKind::Profile,
                "Response style",
                "Prefers concise Vietnamese replies",
            )
            .with_author("main"),
        )
        .await
        .unwrap();
    let main_rule = store
        .save(
            NewMemory::rule(
                MemoryKind::Strategy,
                "Main checklist",
                "Ask before big refactors",
            )
            .with_owner("main")
            .with_author("main"),
        )
        .await
        .unwrap();
    let coder_note = store
        .save(
            NewMemory::rule(
                MemoryKind::Strategy,
                "Desktop Cargo dir",
                "Always run Cargo inside crates/desktop",
            )
            .with_owner("coder")
            .with_author("main"),
        )
        .await
        .unwrap();
    let episode = store
        .save(NewMemory::episode(
            MemoryKind::Fact,
            "Temp debug note",
            "Checked port 28848 today",
        ))
        .await
        .unwrap();

    assert_eq!(shared_rule.owner, MEMORY_SHARED_OWNER);
    assert_eq!(shared_rule.author, "main");
    assert_eq!(shared_rule.tier, MemoryTier::Rule);
    assert_eq!(shared_rule.evidence_count, 1);
    assert_eq!(shared_rule.use_count, 0);
    assert_eq!(
        store.get(&shared_rule.id).await.unwrap().unwrap(),
        shared_rule
    );

    // Main sees shared + main rules only (no coder-owned rules, no raw episodes)
    let main_rules = store.list_rules_for_bot("main", 15).await.unwrap();
    let main_ids: Vec<&str> = main_rules.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(main_ids.len(), 2);
    assert!(main_ids.contains(&shared_rule.id.as_str()));
    assert!(main_ids.contains(&main_rule.id.as_str()));
    assert!(!main_ids.contains(&coder_note.id.as_str()));
    assert!(!main_ids.contains(&episode.id.as_str()));

    // Coder sees shared + coder rules (including the note left by main!)
    let coder_rules = store.list_rules_for_bot("coder", 15).await.unwrap();
    let coder_ids: Vec<&str> = coder_rules.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(coder_ids.len(), 2);
    assert!(coder_ids.contains(&shared_rule.id.as_str()));
    assert!(coder_ids.contains(&coder_note.id.as_str()));
}

#[tokio::test]
async fn searches_fts5_vietnamese_punctuation_tracks_use_count_and_updates() {
    let store = MemoryStore::connect("sqlite::memory:").await.unwrap();

    let coffee = store
        .save(NewMemory::rule(
            MemoryKind::Profile,
            "Thói quen buổi sáng",
            "Thích uống cà phê sữa đá không đường",
        ))
        .await
        .unwrap();
    let db = store
        .save(NewMemory::rule(
            MemoryKind::Fact,
            "Database choice",
            "Store sessions and memory in SQLite",
        ))
        .await
        .unwrap();

    // Vietnamese Unicode search + use_count increment
    let found = store
        .search(&MemoryQuery::default().with_query("cà phê"))
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, coffee.id);

    let refreshed = store.get(&coffee.id).await.unwrap().unwrap();
    assert_eq!(refreshed.use_count, 1);
    assert!(refreshed.last_used_at.is_some());

    // Punctuation-heavy query must not fail FTS5 parser
    let punctuated = store
        .search(&MemoryQuery::default().with_query("SQLite: (memory)?!"))
        .await
        .unwrap();
    assert_eq!(punctuated.len(), 1);
    assert_eq!(punctuated[0].id, db.id);

    // Cross-bot update refreshes FTS5 index & records new author
    let updated = store
        .update(
            &db.id,
            MemoryUpdate {
                author: "coder".into(),
                title: Some("Storage backend".into()),
                content: Some("Migrated backend to Postgres".into()),
                kind: None,
                tier: None,
                owner: None,
                bump_evidence: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(updated.author, "coder");
    assert_eq!(updated.evidence_count, 2);

    assert!(
        store
            .search(&MemoryQuery::default().with_query("SQLite"))
            .await
            .unwrap()
            .is_empty()
    );
    let new_hits = store
        .search(&MemoryQuery::default().with_query("Postgres"))
        .await
        .unwrap();
    assert_eq!(new_hits.len(), 1);
    assert_eq!(new_hits[0].id, db.id);

    // Record usage explicitly (used later by dreaming `used_ids`)
    let bumped = store
        .record_used(std::slice::from_ref(&coffee.id))
        .await
        .unwrap();
    assert_eq!(bumped, 1);
    assert_eq!(store.get(&coffee.id).await.unwrap().unwrap().use_count, 2);
}

#[tokio::test]
async fn supports_supersede_archive_stale_pruning_and_validation() {
    let store = MemoryStore::connect("sqlite::memory:").await.unwrap();

    // Validation rejects blank or oversized fields
    assert!(
        store
            .save(NewMemory::episode(MemoryKind::Fact, "   ", "valid"))
            .await
            .is_err()
    );
    assert!(
        store
            .save(NewMemory::episode(MemoryKind::Fact, "valid", "   "))
            .await
            .is_err()
    );
    assert!(
        store
            .save(NewMemory::episode(
                MemoryKind::Fact,
                "t".repeat(MEMORY_MAX_TITLE_CHARS + 1),
                "valid",
            ))
            .await
            .is_err()
    );
    assert!(
        store
            .save(NewMemory::episode(
                MemoryKind::Fact,
                "valid",
                "x".repeat(MEMORY_MAX_CONTENT_CHARS + 1),
            ))
            .await
            .is_err()
    );

    // Supersede hides old episodes while preserving audit trail
    let ep1 = store
        .save(NewMemory::episode(MemoryKind::Fact, "Obs 1", "Uses Rust"))
        .await
        .unwrap();
    let ep2 = store
        .save(NewMemory::episode(
            MemoryKind::Fact,
            "Obs 2",
            "Uses Rust daily",
        ))
        .await
        .unwrap();
    let rule = store
        .save(
            NewMemory::rule(
                MemoryKind::Profile,
                "Primary language",
                "Builds RushDino in Rust",
            )
            .with_evidence(2),
        )
        .await
        .unwrap();

    let superseded = store
        .supersede(&[ep1.id.clone(), ep2.id.clone()], &rule.id)
        .await
        .unwrap();
    assert_eq!(superseded, 2);
    assert!(store.get(&ep1.id).await.unwrap().is_none());
    assert!(store.get(&ep2.id).await.unwrap().is_none());

    // Archive is idempotent
    assert!(store.archive(&rule.id).await.unwrap());
    assert!(!store.archive(&rule.id).await.unwrap());
    assert!(store.get(&rule.id).await.unwrap().is_none());

    // Stale pruning archives unused episodes & non-profile rules, NEVER profile rules
    let stale_ep = store
        .save(NewMemory::episode(MemoryKind::Fact, "Old ep", "Never used"))
        .await
        .unwrap();
    let stale_strat = store
        .save(NewMemory::rule(
            MemoryKind::Strategy,
            "Old strategy",
            "Never used",
        ))
        .await
        .unwrap();
    let stale_profile = store
        .save(NewMemory::rule(
            MemoryKind::Profile,
            "Name",
            "User's name is Kien",
        ))
        .await
        .unwrap();

    // Backdate timestamps directly to simulate age past TTL
    sqlx::query("UPDATE memories SET created_at = '2020-01-01T00:00:00Z', updated_at = '2020-01-01T00:00:00Z'")
        .execute(store.pool())
        .await
        .unwrap();

    let report = store.prune_stale(14, 90).await.unwrap();
    assert_eq!(report.episodes_pruned, 1);
    assert_eq!(report.rules_pruned, 1);
    assert!(store.get(&stale_ep.id).await.unwrap().is_none());
    assert!(store.get(&stale_strat.id).await.unwrap().is_none());
    assert!(store.get(&stale_profile.id).await.unwrap().is_some());
}

#[test]
fn formats_memory_block_with_id_kind_author_title_and_content() {
    assert!(format_memory_block(&[]).is_none());

    let now = Utc::now();
    let item = MemoryItem {
        id: "mem-1".into(),
        owner: MEMORY_SHARED_OWNER.into(),
        author: "main".into(),
        tier: MemoryTier::Rule,
        kind: MemoryKind::Profile,
        title: "Language".into(),
        content: "Speaks Vietnamese".into(),
        session_id: None,
        source_seq: None,
        evidence_count: 1,
        use_count: 0,
        last_used_at: None,
        superseded_by: None,
        created_at: now,
        updated_at: now,
    };

    let block = format_memory_block(std::slice::from_ref(&item)).unwrap();
    assert!(block.starts_with("[Long-term memory]"));
    assert!(block.contains(&item.id));
    assert!(block.contains("profile · by main"));
    assert!(block.contains("Language: Speaks Vietnamese"));
}
