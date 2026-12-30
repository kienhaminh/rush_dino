//! Skydive's screen stream and ordered JSON control channel.
use std::{
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use serde_json::Value;
use tokio::{
    sync::{mpsc, watch},
    time::{MissedTickBehavior, interval, timeout},
};
use webrtc::{
    api::{
        APIBuilder,
        interceptor_registry::{configure_nack, configure_twcc_receiver_only},
        media_engine::{MIME_TYPE_H264, MIME_TYPE_OPUS, MediaEngine},
    },
    data_channel::{RTCDataChannel, data_channel_init::RTCDataChannelInit},
    interceptor::registry::Registry,
    media::Sample,
    peer_connection::{
        RTCPeerConnection, peer_connection_state::RTCPeerConnectionState,
        sdp::session_description::RTCSessionDescription,
    },
    rtp::extension::{HeaderExtension, abs_send_time_extension::unix2ntp},
    rtp_transceiver::rtp_codec::{
        RTCRtpCodecCapability, RTCRtpCodecParameters, RTCRtpHeaderExtensionCapability, RTPCodecType,
    },
    track::track_local::track_local_static_sample::TrackLocalStaticSample,
    util::{Marshal, MarshalSize},
};

const ABS_CAPTURE_TIME: &str = "http://www.webrtc.org/experiments/rtp-hdrext/abs-capture-time";

// The short form carries a single 64-bit NTP timestamp in network byte order.
// Capture and sender reports share the same clock, so no clock offset is needed.
struct CaptureTime(SystemTime);

impl MarshalSize for CaptureTime {
    fn marshal_size(&self) -> usize {
        8
    }
}

impl Marshal for CaptureTime {
    fn marshal_to(&self, buf: &mut [u8]) -> webrtc::util::Result<usize> {
        let out = buf
            .get_mut(..self.marshal_size())
            .ok_or(webrtc::util::Error::ErrBufferShort)?;
        out.copy_from_slice(&unix2ntp(self.0).to_be_bytes());
        Ok(out.len())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Connecting,
    Open,
    Closed,
}

pub(super) struct Peer {
    connection: Arc<RTCPeerConnection>,
    offer: String,
    screen: Arc<TrackLocalStaticSample>,
    channel: Arc<RTCDataChannel>,
    events: mpsc::Receiver<(Instant, Bytes)>,
    state: watch::Receiver<State>,
    shutdown: watch::Sender<()>,
}

fn track(
    media: &mut MediaEngine,
    id: &str,
    kind: RTPCodecType,
    payload_type: u8,
    capability: RTCRtpCodecCapability,
) -> Result<Arc<TrackLocalStaticSample>> {
    media.register_codec(
        RTCRtpCodecParameters {
            capability: capability.clone(),
            payload_type,
            ..Default::default()
        },
        kind,
    )?;
    Ok(Arc::new(TrackLocalStaticSample::new(
        capability,
        id.into(),
        "skydive".into(),
    )))
}

impl Peer {
    pub(super) async fn new() -> Result<Self> {
        let mut media = MediaEngine::default();
        let screen = track(
            &mut media,
            "screen",
            RTPCodecType::Video,
            102,
            RTCRtpCodecCapability {
                mime_type: MIME_TYPE_H264.into(),
                clock_rate: 90_000,
                sdp_fmtp_line:
                    "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f".into(),
                ..Default::default()
            },
        )?;
        let audio = track(
            &mut media,
            "audio",
            RTPCodecType::Audio,
            111,
            RTCRtpCodecCapability {
                mime_type: MIME_TYPE_OPUS.into(),
                clock_rate: 48_000,
                channels: 2,
                sdp_fmtp_line: "minptime=10;useinbandfec=1".into(),
                ..Default::default()
            },
        )?;
        media.register_header_extension(
            RTCRtpHeaderExtensionCapability {
                uri: ABS_CAPTURE_TIME.into(),
            },
            RTPCodecType::Video,
            None,
        )?;
        // Peers without abs-capture-time need multiple RTP/NTP pairs during warmup.
        use webrtc::interceptor::report::{receiver::ReceiverReport, sender::SenderReport};
        let mut interceptors = configure_nack(Registry::new(), &mut media);
        interceptors.add(Box::new(ReceiverReport::builder()));
        interceptors.add(Box::new(
            SenderReport::builder().with_interval(Duration::from_millis(100)),
        ));
        let interceptors = configure_twcc_receiver_only(interceptors, &mut media)?;
        let api = APIBuilder::new()
            .with_media_engine(media)
            .with_interceptor_registry(interceptors)
            .build();
        let connection = Arc::new(api.new_peer_connection(Default::default()).await?);

        // A separate owner can finish async cleanup even if setup or close is cancelled.
        let (shutdown, mut stop) = watch::channel(());
        let transport = connection.clone();
        tokio::spawn(async move {
            let _ = stop.changed().await;
            let _ = transport.close().await;
        });

        let (status, state) = watch::channel(State::Connecting);
        for local in [screen.clone(), audio.clone()] {
            let sender = connection.add_track(local).await?;
            let mut stop = shutdown.subscribe();
            tokio::spawn(async move {
                // Reading RTCP drives the report and retransmission interceptors.
                tokio::select! {
                    _ = stop.changed() => (),
                    _ = async { while sender.read_rtcp().await.is_ok() {} } => (),
                }
            });
        }
        connection.on_track(Box::new(|track, _, _| {
            Box::pin(async move {
                // The service may send audio even in a text-only session.
                while track.read_rtp().await.is_ok() {}
            })
        }));

        let channel = connection
            .create_data_channel(
                "",
                Some(RTCDataChannelInit {
                    negotiated: Some(0),
                    ordered: Some(true),
                    ..Default::default()
                }),
            )
            .await?;
        let (tx, events) = mpsc::channel(128);
        observe(&connection, &channel, tx, status.clone());
        let mut stop = shutdown.subscribe();
        let mut ready = state.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = stop.changed() => (),
                _ = async {
                    let _ = ready.wait_for(|s| *s != State::Connecting).await;
                    let open = *ready.borrow() == State::Open;
                    if open && silence(audio).await.is_err() {
                        status.send_replace(State::Closed);
                    }
                } => (),
            }
        });

        let offer = connection.create_offer(None).await?;
        let mut gathered = connection.gathering_complete_promise().await;
        connection.set_local_description(offer).await?;
        timeout(Duration::from_secs(5), gathered.recv())
            .await
            .context("WebRTC ICE gathering timed out")?;
        let offer = connection
            .local_description()
            .await
            .context("Missing local WebRTC offer")?
            .sdp;
        Ok(Self {
            connection,
            offer,
            screen,
            channel,
            events,
            state,
            shutdown,
        })
    }

    pub(super) fn offer(&self) -> &str {
        &self.offer
    }

    pub(super) async fn answer(&self, sdp: String) -> Result<()> {
        let answer = RTCSessionDescription::answer(sdp)?;
        self.connection.set_remote_description(answer).await?;
        let mut state = self.state.clone();
        let ready = timeout(
            Duration::from_secs(15),
            state.wait_for(|s| *s != State::Connecting),
        )
        .await
        .context("WebRTC data channel timed out")??;
        ensure!(*ready == State::Open, "WebRTC connection failed");
        Ok(())
    }

    /// One Annex B access unit per frame, paced by the capture loop at 10 fps.
    pub(super) async fn video(&self, bytes: Bytes, captured_at: SystemTime) -> Result<()> {
        // AX operations can delay sends. Stamp all fragments with the frame's
        // pre-queue time. The track emits only negotiated header extensions.
        self.screen
            .write_sample_with_extensions(
                &Sample {
                    data: bytes,
                    duration: Duration::from_millis(100),
                    ..Default::default()
                },
                &[HeaderExtension::Custom {
                    uri: ABS_CAPTURE_TIME.into(),
                    extension: Box::new(CaptureTime(captured_at)),
                }],
            )
            .await?;
        Ok(())
    }

    pub(super) async fn send(&self, event: &Value) -> Result<()> {
        let text = serde_json::to_string(event)?;
        ensure!(
            self.channel
                .buffered_amount()
                .await
                .saturating_add(text.len())
                <= 1_048_576,
            "WebRTC send queue full"
        );
        self.channel.send_text(text).await?;
        Ok(())
    }

    pub(super) fn open(&self) -> bool {
        *self.state.borrow() == State::Open
    }

    pub(super) async fn recv(&mut self) -> Result<(Instant, Value)> {
        tokio::select! {
            biased;
            _ = self.state.wait_for(|s| *s == State::Closed) => anyhow::bail!("WebRTC data channel closed"),
            bytes = self.events.recv() => {
                let (at,data)=bytes.context("WebRTC events ended")?; Ok((at,serde_json::from_slice(&data)?))
            }
        }
    }

    pub(super) async fn close(&self) {
        self.shutdown.send_replace(());
        self.shutdown.closed().await;
    }
}

fn observe(
    connection: &RTCPeerConnection,
    channel: &RTCDataChannel,
    tx: mpsc::Sender<(Instant, Bytes)>,
    status: watch::Sender<State>,
) {
    let opened = status.clone();
    channel.on_open(Box::new(move || {
        opened.send_if_modified(|s| {
            if *s != State::Connecting {
                return false;
            }
            *s = State::Open;
            true
        });
        Box::pin(async {})
    }));
    let closed = status.clone();
    channel.on_close(Box::new(move || {
        closed.send_replace(State::Closed);
        Box::pin(async {})
    }));
    let failed = status.clone();
    connection.on_peer_connection_state_change(Box::new(move |state| {
        if matches!(
            state,
            RTCPeerConnectionState::Failed | RTCPeerConnectionState::Closed
        ) {
            failed.send_replace(State::Closed);
        }
        Box::pin(async {})
    }));
    channel.on_message(Box::new(move |message| {
        // Never skip an event and then execute a later command out of order.
        // WebRTC dispatches on_open independently from its read loop.
        let closed = *status.borrow() == State::Closed;
        if !closed && tx.try_send((Instant::now(), message.data)).is_err() {
            status.send_replace(State::Closed);
        }
        Box::pin(async {})
    }));
}

async fn silence(audio: Arc<TrackLocalStaticSample>) -> Result<()> {
    // A 20 ms Opus silence packet satisfies the audio track without opening a mic.
    let sample = Sample {
        data: Bytes::from_static(&[0xf8, 0xff, 0xfe]),
        duration: Duration::from_millis(20),
        ..Default::default()
    };
    let mut clock = interval(sample.duration);
    clock.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        clock.tick().await;
        audio.write_sample(&sample).await?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_time_uses_ntp_seconds_and_fraction() -> Result<()> {
        let time = CaptureTime(SystemTime::UNIX_EPOCH + Duration::from_millis(500));
        let mut buf = [0; 8];
        assert!(time.marshal_to(&mut buf[..7]).is_err());
        assert_eq!(time.marshal_to(&mut buf)?, 8);
        assert_eq!(buf, [0x83, 0xaa, 0x7e, 0x80, 0x80, 0, 0, 0]);
        Ok(())
    }

    #[tokio::test]
    async fn offers_screen_audio_and_ordered_events_and_closes_on_drop() -> Result<()> {
        let peer = Peer::new().await?;
        let offer = peer.offer();
        assert!(offer.contains("a=rtpmap:102 H264/90000"));
        assert!(offer.contains("a=msid:skydive screen"));
        assert!(
            offer
                .lines()
                .any(|line| { line.starts_with("a=extmap:") && line.ends_with(ABS_CAPTURE_TIME) })
        );
        assert!(offer.contains("a=rtpmap:111 opus/48000/2"));
        assert!(offer.contains("m=application"));
        assert!(peer.channel.negotiated());
        assert!(peer.channel.ordered());
        assert_eq!(peer.channel.id(), 0);
        assert_eq!(peer.channel.label(), "");

        let connection = peer.connection.clone();
        drop(peer);
        timeout(Duration::from_secs(3), async {
            while connection.connection_state() != RTCPeerConnectionState::Closed {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?;
        Ok(())
    }
}
