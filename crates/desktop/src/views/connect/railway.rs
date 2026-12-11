use super::*;
use crate::client::{railway_login, railway_pair, railway_projects};
use railway_projects::RailwayTarget;

/// Discovery is optional when the server address is already known.
pub(super) enum RailwayPhase {
    SigningIn,
    Choose { targets: Vec<RailwayTarget> },
    Registering,
}

impl ServerConnectView {
    pub(super) fn start_railway(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.phase, PairPhase::Idle | PairPhase::Error(_)) {
            return;
        }
        #[cfg(target_os = "macos")]
        self.app_state
            .update(cx, |state, _| state.cancel_local_attempt());
        let address = self.url_input.read(cx).value().to_string();
        if !address.trim().is_empty() {
            match railway_pair::server_origin(&address) {
                Ok(url) => self.approve_railway_target(url, cx),
                Err(message) => {
                    self.phase = PairPhase::Error(message);
                    cx.notify();
                }
            }
            return;
        }
        self.phase = PairPhase::Railway(RailwayPhase::SigningIn);
        self.railway_request(cx, async {
            let token = railway_login::login().await?;
            let targets = railway_projects::list(&token).await?;
            if targets.is_empty() {
                return Err("No public Railway services found. Select the project that hosts your RushDino server when signing in.".into());
            }
            Ok(targets)
        }, |_, targets, _| Ok(PairPhase::Railway(RailwayPhase::Choose { targets })));
    }

    fn connect_railway_target(&mut self, index: usize, cx: &mut Context<Self>) {
        let PairPhase::Railway(RailwayPhase::Choose { targets }) = &self.phase else {
            return;
        };
        let Some(target) = targets.get(index).cloned() else {
            return;
        };
        self.approve_railway_target(target.url, cx);
    }

    fn approve_railway_target(&mut self, url: String, cx: &mut Context<Self>) {
        let device_name = self.device_name_input.read(cx).value().to_string();
        self.phase = PairPhase::Railway(RailwayPhase::Registering);
        self.railway_request(
            cx,
            async move {
                let token = railway_pair::issue_code(&url).await?;
                let connected =
                    pairing::connect_with_code(&url, &token, None, &device_name).await?;
                Ok((connected, url))
            },
            |view, (connected, url), cx| {
                view.save_server(connected, url, cx)?;
                Ok(PairPhase::Idle)
            },
        );
    }

    fn railway_request<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        request: impl Future<Output = Result<T, String>> + Send + 'static,
        finish: impl FnOnce(&mut Self, T, &mut Context<Self>) -> Result<PairPhase, String> + 'static,
    ) {
        let mut tasks = tokio::task::JoinSet::new();
        tasks.spawn_on(request, self.app_state.read(cx).runtime().handle());
        // Dropping the view task on cancel also drops the JoinSet and closes the callback listener.
        self.poll_task = Some(cx.spawn(async move |this, cx| {
            let result = tasks
                .join_next()
                .await
                .and_then(Result::ok)
                .unwrap_or_else(|| Err("Railway connection interrupted. Try again.".into()));
            let _ = this.update(cx, |view, cx| {
                view.phase = result
                    .and_then(|v| finish(view, v, cx))
                    .unwrap_or_else(PairPhase::Error);
                cx.notify();
            });
        }));
        cx.notify();
    }
}

pub(super) fn panel(
    phase: &RailwayPhase,
    rush: &RushTheme,
    cx: &mut Context<ServerConnectView>,
) -> gpui::AnyElement {
    let mut content =
        v_flex()
            .p_4()
            .gap_3()
            .child(
                div()
                    .text_color(rush.text)
                    .text_size(TYPE_SECONDARY)
                    .child(match phase {
                        RailwayPhase::SigningIn => "Authorize RushDino in your browser…",
                        RailwayPhase::Choose { .. } => "Choose your RushDino service",
                        RailwayPhase::Registering => "Approve this device in your browser…",
                    }),
            );
    if let RailwayPhase::Choose { targets, .. } = phase {
        for (idx, target) in targets.iter().enumerate() {
            content = content.child(
                secondary_button(("railway-service", idx))
                    .label(target.label.clone())
                    .on_click(
                        cx.listener(move |view, _, _, cx| view.connect_railway_target(idx, cx)),
                    ),
            );
        }
    }
    content = content.child(
        ghost_button("cancel-railway")
            .label("Cancel")
            .on_click(cx.listener(|view, _, _, cx| view.cancel_pair(cx))),
    );
    content.into_any_element()
}
