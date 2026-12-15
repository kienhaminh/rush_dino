use colored::Colorize;

use rushdino_common::{asset_sync, init, Result};

use crate::commands::release_updater::{self, ReleaseChannel};

pub async fn run(beta: bool, version: Option<String>) -> Result<()> {
    if let Ok(client) = crate::api_client::ApiClient::try_new() {
        if let Ok(health) = client.get("/healthz").await {
            if health["managed_service"] == true {
                if beta || version.is_some() {
                    return Err(rushdino_common::AppError::Validation(
                        "stop the managed service before selecting a beta or pinned version".into(),
                    ));
                }
                let result = client
                    .post("/api/version/upgrade", serde_json::json!({}))
                    .await?;
                println!("{result}");
                return Ok(());
            }
        }
    }
    let channel = if beta {
        ReleaseChannel::Beta
    } else if version.is_some() {
        ReleaseChannel::Pinned
    } else {
        ReleaseChannel::Stable
    };

    let status = release_updater::upgrade(channel, version).await?;
    println!("{}", status.green());

    // Pristine skill files take the remote catalog's version; edited ones are kept.
    let home = init::canonical_home_dir();
    asset_sync::ensure_bundled_core_skills(&home)?;
    match asset_sync::sync_skills_online(&home).await {
        Ok(report) => println!(
            "{} Synced shipped skills (installed: {}, updated: {})",
            "✔".green(),
            report.installed,
            report.updated
        ),
        Err(err) => println!(
            "{} Could not sync skills online ({err}); run `rushdino skills sync` later",
            "⚠".yellow()
        ),
    }

    Ok(())
}

pub async fn run_downgrade(version: String) -> Result<()> {
    if managed_service_running().await {
        return Err(rushdino_common::AppError::Validation(
            "stop the managed service before downgrading; it would otherwise restart on the older binary".into(),
        ));
    }
    let status = release_updater::downgrade(version).await?;
    println!("{}", status.green());
    println!(
        "{} An older release cannot open a database migrated by a newer one; restore a matching backup before starting it.",
        "!".yellow()
    );
    Ok(())
}

async fn managed_service_running() -> bool {
    let Ok(client) = crate::api_client::ApiClient::try_new() else {
        return false;
    };
    client
        .get("/healthz")
        .await
        .is_ok_and(|health| health["managed_service"] == true)
}
