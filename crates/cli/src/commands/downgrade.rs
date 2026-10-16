use rushdino_common::Result;

pub async fn run(version: String) -> Result<()> {
    crate::commands::upgrade::run_downgrade(version).await
}
