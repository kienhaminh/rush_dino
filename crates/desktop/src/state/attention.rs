//! Active background run status read from `/api/background/status` on the 5-second poll.

use std::collections::BTreeMap;

use gpui::Context;

use super::AppState;
use crate::views::settings::background::ActiveBackgroundRunEntry;

/// When the first of the runs under way for each source began.
fn runs_since(runs: &[ActiveBackgroundRunEntry]) -> BTreeMap<String, String> {
    let mut since = BTreeMap::new();
    for run in runs.iter().filter(|run| run.state == "running") {
        let Some(at) = &run.started_at else { continue };
        since
            .entry(run.source.clone())
            .and_modify(|first: &mut String| *first = at.min(first).clone())
            .or_insert_with(|| at.clone());
    }
    since
}

impl AppState {
    /// Re-reads active background runs for the menu bar status.
    pub(crate) fn refresh_background_runs(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.background_runs_request = self.background_runs_request.wrapping_add(1);
        let request = self.background_runs_request;
        let generation = self.connection_generation;
        self.spawn_tokio(
            cx,
            async move { api.get_json("/api/background/status").await },
            move |state, bg_result, cx| {
                if generation != state.connection_generation
                    || request != state.background_runs_request
                {
                    return;
                }
                let mut changed = false;
                if let Ok(status) = bg_result
                    && let Ok(parsed) = crate::views::settings::background::parse_status(&status)
                {
                    let count = parsed.active_runs.len();
                    if state.active_background_runs != count {
                        state.active_background_runs = count;
                        changed = true;
                    }
                    let since = runs_since(&parsed.active_runs);
                    if state.runs_since != since {
                        state.runs_since = since;
                        changed = true;
                    }
                }
                if changed {
                    cx.notify();
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_since_picks_earliest_running_timestamp_per_source() {
        let run = |state: &str, bot: &str, started_at: Option<&str>| ActiveBackgroundRunEntry {
            id: "r".to_owned(),
            title: String::new(),
            state: state.to_owned(),
            source: format!("agent:{bot}"),
            parent_session_id: None,
            started_at: started_at.map(str::to_owned),
            updated_at: String::new(),
        };
        let since = runs_since(&[
            run("running", "a", Some("2026-12-24T16:20:00Z")),
            run("running", "a", Some("2026-12-24T16:05:00Z")),
            run("queued", "b", None),
            run("waiting", "c", Some("2026-12-24T12:00:00Z")),
        ]);
        let first = ("agent:a".to_owned(), "2026-12-24T16:05:00Z".to_owned());
        assert_eq!(since, BTreeMap::from([first]));
    }
}
