//! The single operator identity: the authenticated principal every signed request resolves to.

use sqlx::SqlitePool;

/// Inserted only by the auth middleware once the request authenticated (ADR 0063); never from
/// actor fields.
#[derive(Clone)]
pub struct AuthenticatedOperator {
    pub(crate) id: String,
}

pub struct OperatorIdentity {
    operator_id: String,
}

impl OperatorIdentity {
    pub(crate) async fn new(pool: &SqlitePool) -> rushdino_common::Result<Self> {
        sqlx::query("INSERT OR IGNORE INTO operator (singleton, operator_id) VALUES (1, ?)")
            .bind(uuid::Uuid::new_v4().to_string())
            .execute(pool)
            .await?;
        let operator_id =
            sqlx::query_scalar("SELECT operator_id FROM operator WHERE singleton = 1")
                .fetch_one(pool)
                .await?;
        Ok(Self { operator_id })
    }

    pub(crate) fn principal(&self) -> AuthenticatedOperator {
        AuthenticatedOperator {
            id: self.operator_id.clone(),
        }
    }
}
