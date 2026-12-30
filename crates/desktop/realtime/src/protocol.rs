//! Skydive v1. Never execute partial commands or arbitrary text.
use super::peer::Peer;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

pub async fn signal(peer: &Peer, token: String) -> Result<String> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(15))
        .user_agent("RushDino/0.1 (macOS) SkydiveEvents/1")
        .build()?;
    let body = json!({"session":{"type":"skydive","frame_telemetry":true,"computer":{
        "platform":"macos","command_extensions":["confirm","hangup"],
        "timing":{"sleep_mode":"relative","client_monotonic":true,"client_action_freshness":true},
        "keyboard":{"keys":[],"symbolic_hotkeys":[]},"drawing":{"supported":[]},"previews":["label_text"]}},
        "transport":{"type":"webrtc","dcid":0,"sdp":peer.offer()}});
    let response = client
        .post("https://chatgpt.com/realtime/sd")
        .bearer_auth(token)
        .json(&body)
        .send()
        .await?;
    ensure!(
        response.status().is_success(),
        "Transceiver signaling HTTP {}",
        response.status()
    );
    let data: Value = response.json().await?;
    let id = data["session"]["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("Missing session ID")?;
    peer.answer(
        data["transport"]["sdp"]
            .as_str()
            .context("Missing WebRTC answer")?
            .to_owned(),
    )
    .await?;
    Ok(id.to_owned())
}

pub fn id() -> String {
    Uuid::new_v4().to_string()
}

#[derive(Default)]
pub struct Events {
    pub request: String,
    pub created: bool,
    accepted: bool,
    checks: HashSet<String>,
    seen: HashSet<String>,
    started: HashMap<String, u64>,
    last_frame: u64,
    pub missing_frames: u8,
    pub early: u8,
    after: Option<std::time::Instant>,
    premature: HashSet<String>,
    ready: Option<(String, String)>,
}

impl Events {
    pub fn new() -> Self {
        Self {
            request: id(),
            ..Self::default()
        }
    }
    pub fn begin_decision(&mut self, at: std::time::Instant) {
        self.after = Some(at);
        self.premature.extend(self.started.keys().cloned());
    }
    pub fn idle(&self) -> bool {
        self.ready.is_none()
            && self.checks.is_empty()
            && self.started.is_empty()
            && self.premature.is_empty()
    }
    pub fn check_review_state(&self) -> Result<()> {
        ensure!(self.ready.is_none(), "Overlapping navigation proposal");
        ensure!(
            self.checks.is_empty(),
            "New safety check during navigation review"
        );
        Ok(())
    }
    pub fn take(&mut self) -> Option<(String, String)> {
        if self.checks.is_empty() {
            self.ready.take()
        } else {
            None
        }
    }
    #[cfg(test)]
    fn handle(&mut self, event: &Value, session: &str) -> Result<Vec<Value>> {
        self.received(event, session, std::time::Instant::now())
    }
    fn received(
        &mut self,
        event: &Value,
        session: &str,
        at: std::time::Instant,
    ) -> Result<Vec<Value>> {
        let mut rejected = vec![];
        match event["type"].as_str().unwrap_or_default() {
            "session.created" => {
                ensure!(
                    !self.created && event["session"]["id"] == session,
                    "Unexpected session"
                );
                self.created = true;
            }
            "session.closed" | "error" | "tool.call" | "delegation.created" => {
                bail!("Transceiver stopped or requested unsupported tool")
            }
            // Result reports can be acknowledged on the same channel. Only
            // the original typed prompt may authorize starting the loop.
            "input.accepted" if !self.accepted => {
                ensure!(
                    self.created && event["client_event_id"] == self.request,
                    "Unmatched prompt"
                );
                self.accepted = true;
            }
            "computer.safety.started" => {
                self.checks.insert(
                    event["check_id"]
                        .as_str()
                        .context("Missing check id")?
                        .to_owned(),
                );
            }
            "computer.safety.finished" => {
                ensure!(event["outcome"] == "allowed", "Computer safety stop");
                self.checks
                    .remove(event["check_id"].as_str().context("Missing check id")?);
            }
            "computer.commands" => {
                for update in event["updates"]
                    .as_array()
                    .context("Invalid command list")?
                {
                    let key = update["command_id"]
                        .as_str()
                        .filter(|s| !s.is_empty() && s.len() < 256)
                        .context("Invalid command ID")?;
                    if self.after.is_some_and(|boundary| at < boundary) {
                        self.premature.insert(key.to_owned());
                    }
                    let frame = update["input_video_capture_ntp_ms"]
                        .as_u64()
                        .filter(|x| *x > 0);
                    match update["op"].as_str() {
                        Some("begin" | "delta") => {
                            self.started.entry(key.to_owned()).or_insert(0);
                            if let Some(n) = frame {
                                self.started.insert(key.to_owned(), n);
                            }
                            continue;
                        }
                        Some("ready") => {}
                        _ => bail!("Cancelled or unsupported update"),
                    }
                    ensure!(self.seen.insert(key.to_owned()), "Repeated command");
                    if self.premature.remove(key) {
                        self.early += 1;
                        ensure!(self.early <= 8, "Too many premature proposals");
                        self.started.remove(key);
                        rejected
                            .push(json!({"command_id":key,"status":"failed","code":"stale_frame"}));
                        continue;
                    }
                    let previous = self.started.remove(key);
                    let cmd = &update["command"];
                    if cmd["type"] == "computer.label" {
                        rejected.push(json!({"command_id":key,"status":"failed","code":"unsupported_command"}));
                        continue;
                    }
                    ensure!(
                        self.accepted && self.ready.is_none() && cmd["type"] == "computer.text",
                        "Unsupported or unsolicited command"
                    );
                    let Some(stamp) = frame.or(previous).filter(|n| *n > 0) else {
                        self.missing_frames += 1;
                        ensure!(self.missing_frames <= 3, "Video timestamp unavailable");
                        rejected
                            .push(json!({"command_id":key,"status":"failed","code":"stale_frame"}));
                        continue;
                    };
                    ensure!(stamp > self.last_frame, "Stale frame");
                    self.last_frame = stamp;
                    let text = cmd["text"]
                        .as_str()
                        .filter(|s| s.len() <= 256)
                        .context("Invalid proposal")?;
                    self.ready = Some((key.to_owned(), text.trim().to_owned()));
                }
            }
            _ => {}
        }
        ensure!(
            self.seen.len() + self.premature.len() + self.started.len() + self.checks.len() < 256,
            "Too many events"
        );
        Ok(rejected)
    }

    pub async fn next(&mut self, peer: &mut Peer, session: &str) -> Result<()> {
        let (at, event) = peer.recv().await?;
        let rejected = self.received(&event, session, at)?;
        if !rejected.is_empty() {
            report(peer, rejected).await?;
        }
        Ok(())
    }
}

pub async fn report(peer: &Peer, results: Vec<Value>) -> Result<()> {
    peer.send(&json!({"type":"computer.command.results","event_id":id(),"results":results}))
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accepted() -> Result<Events> {
        let mut events = Events::new();
        events.handle(
            &json!({"type":"session.created","session":{"id":"fixture"}}),
            "fixture",
        )?;
        events.handle(
            &json!({"type":"input.accepted","client_event_id":events.request}),
            "fixture",
        )?;
        Ok(events)
    }

    fn command(key: &str, time: u64) -> Value {
        json!({"type":"computer.commands","updates":[{"op":"ready","command_id":key,
            "input_video_capture_ntp_ms":time,"command":{"type":"computer.text","text":"1"}}]})
    }

    #[test]
    fn one_prompt_allows_distinct_commands_on_new_frames() -> Result<()> {
        let mut events = accepted()?;
        for n in 1..=3 {
            let key = n.to_string();
            events.handle(&command(&key, n), "fixture")?;
            assert_eq!(events.take(), Some((key, "1".to_owned())));
            assert!(events.take().is_none());
        }
        assert!(events.handle(&command("3", 4), "fixture").is_err());
        assert!(events.handle(&command("4", 3), "fixture").is_err());
        Ok(())
    }

    #[test]
    fn discard_even_a_partial_proposal_started_before_ack() -> Result<()> {
        let mut events = accepted()?;
        let now = std::time::Instant::now();
        events.handle(
            &json!({"type":"computer.commands","updates":[{"op":"begin","command_id":"pre"}]}),
            "fixture",
        )?;
        events.begin_decision(now);
        let early = events.received(&command("pre", 1), "fixture", now)?;
        assert_eq!(early[0]["code"], "stale_frame");
        events.received(
            &json!({"type":"computer.commands","updates":[{"op":"begin","command_id":"a"}]}),
            "fixture",
            now - std::time::Duration::from_millis(1),
        )?;
        let rejected = events.received(&command("a", 1), "fixture", now)?;
        assert_eq!(rejected[0]["code"], "stale_frame");
        assert!(events.take().is_none());
        events.handle(&command("b", 2), "fixture")?;
        assert!(events.take().is_some());
        Ok(())
    }

    #[test]
    fn missing_capture_time_never_reuses_another_commands_frame() -> Result<()> {
        let mut events = accepted()?;
        events.handle(&command("first", 10), "fixture")?;
        assert!(events.take().is_some());
        let mut untimed = command("missing", 11);
        untimed["updates"][0]
            .as_object_mut()
            .unwrap()
            .remove("input_video_capture_ntp_ms");
        let rejected = events.handle(&untimed, "fixture")?;
        assert_eq!(rejected[0]["code"], "stale_frame");
        assert!(events.take().is_none());
        assert_eq!(events.missing_frames, 1);
        events.handle(&command("fresh", 11), "fixture")?;
        assert_eq!(events.take(), Some(("fresh".into(), "1".into())));
        Ok(())
    }

    #[test]
    fn untimed_commands_require_a_new_proposal() -> Result<()> {
        let mut events = accepted()?;
        for i in 0..3 {
            let rejected = events.handle(&command(&i.to_string(), 0), "fixture")?;
            assert_eq!(rejected[0]["code"], "stale_frame");
            assert!(events.take().is_none());
            events.handle(
                &json!({"type":"input.accepted","client_event_id":"receipt"}),
                "fixture",
            )?;
        }
        assert!(events.handle(&command("extra", 0), "fixture").is_err());
        Ok(())
    }

    #[test]
    fn partial_and_blocked_inputs_never_execute() -> Result<()> {
        let mut events = accepted()?;
        events.handle(&json!({"type":"computer.commands","updates":[{"op":"delta","command_id":"c","append":"1"}]}),"fixture")?;
        assert!(events.take().is_none());
        events.handle(
            &json!({"type":"computer.safety.started","check_id":"guard"}),
            "fixture",
        )?;
        events.handle(&command("c", 1), "fixture")?;
        assert!(events.take().is_none());
        assert!(events.handle(&json!({"type":"computer.safety.finished","outcome":"blocked","check_id":"guard"}),"fixture").is_err());
        Ok(())
    }

    #[test]
    fn navigation_review_stops_on_new_commands_or_pending_safety_checks() -> Result<()> {
        let mut events = accepted()?;
        events.handle(&command("first", 1), "fixture")?;
        assert!(events.take().is_some());
        events.check_review_state()?;
        events.handle(&command("second", 2), "fixture")?;
        assert!(events.check_review_state().is_err());

        let mut events = accepted()?;
        events.handle(
            &json!({"type":"computer.safety.started","check_id":"guard"}),
            "fixture",
        )?;
        assert!(events.check_review_state().is_err());
        Ok(())
    }

    #[test]
    fn command_requires_session_and_acceptance() -> Result<()> {
        assert!(Events::new().handle(&command("c", 1), "fixture").is_err());
        let mut events = accepted()?;
        let mut other = command("c", 2);
        other["updates"][0]["command"]["type"] = json!("computer.click");
        assert!(events.handle(&other, "fixture").is_err());
        Ok(())
    }
}
