//! CLI adapter for the managed update service.
use clap::Args;
use rushdino_common::Result;

#[derive(Debug, Args)]
pub struct UpdatesArgs {
    #[command(subcommand)]
    pub command: crate::updater::UpdateAction,
}

pub async fn run(args: UpdatesArgs) -> Result<()> {
    crate::updater::execute(args.command).await
}
