//! Compatibility for homes created by 0.1.10. New homes use the current baseline.
use std::{borrow::Cow, sync::LazyLock};

use sqlx::migrate::{Migration, MigrationType, Migrator};

pub(super) const BASELINE: i64 = 20270121000000;

// The caller found this exact version in _sqlx_migrations under the writer lock.
// SQLx needs only the released checksum to validate an already applied migration.
pub(super) static MIGRATOR: LazyLock<Migrator> = LazyLock::new(|| {
    let baseline = Migration {
        version: BASELINE,
        description: "initial".into(),
        migration_type: MigrationType::Simple,
        sql: "".into(),
        checksum: hex::decode("3e00b3f1f5c091b88745c740c521fb3dde7596e387616ff9fa3c02141adafb108785665876cb5a9b3f6394b3967d10af")
            .expect("published SHA-384 checksum").into(),
        no_tx: false,
    };
    let bridge = Migration::new(
        20270123000000,
        "bridge".into(),
        MigrationType::Simple,
        include_str!("bridge.sql").into(),
        false,
    );
    let mut migrations = vec![baseline, bridge];
    migrations.extend_from_slice(&super::MIGRATOR.migrations[1..]);
    Migrator {
        migrations: migrations.into(),
        ..Migrator::DEFAULT
    }
});

/// The profile conversion reads team_role before SQLx removes the old rules column.
pub(super) async fn prepare(conn: &mut sqlx::SqliteConnection) -> crate::error::Result<()> {
    Migrator {
        migrations: Cow::Borrowed(&MIGRATOR.migrations[..2]),
        ..Migrator::DEFAULT
    }
    .run_direct(conn)
    .await?;
    Ok(())
}
