# Voice qua OAuth của RushDino

Ngày kiểm tra: 2026-09-28. Codex CLI `0.157.1`; Chrome `154.0.8037.57`. Worktree `oauth-voice`, nhánh `docs/oauth-voice-research`, base `f836c8a6658b0265f97ff2d9b56bdfd0360c59f0` trên `dev`.

**Đã thử thành công: external OAuth đang lưu trong RushDino có thể mở voice WebRTC qua Codex app-server và nhận audio thật.** Probe nhận SDP answer, kết nối ICE/DTLS và events data channel, gửi text yêu cầu nói `Hello RushDino.`, nhận đúng transcript và lưu audio giải mã được. Không dùng API key, micro, credential riêng của Codex hoặc refresh token.

Kết luận áp dụng cho account/token/build đã thử. Đây là bằng chứng text → voice qua WebRTC; chưa kiểm chứng microphone input, nhận dạng tiếng Việt, ngắt lời, quota hoặc handoff vào agent RushDino. Chưa tích hợp voice vào app.

## Bằng chứng

| Kiểm tra | Kết quả | Artifact |
|---|---|---|
| Schema từ CLI trên máy | 6 realtime method ở experimental; transport WebRTC nhận SDP | [Schema](schema-summary.json) |
| External OAuth + WebSocket V1/V2/V3 | Đều bị từ chối `realtime conversation requires API key auth` | [V1](live-probe-v1/result.json), [V2](live-probe-v2/result.json), [V3](live-probe/result.json) |
| WebRTC peer cục bộ | SDP có audio Opus, ICE/DTLS và events channel | [SDP probe](webrtc-local/result.json) |
| Tone WebRTC loopback sau khi sửa peer | Audio có tín hiệu; recorder hoạt động | [Loopback](webrtc-loopback-playout/result.json) |
| External OAuth + WebRTC V3 | Login, SDP answer, peer, transcript, audio và stop đều thành công | [Live result](webrtc-live/result.json) |
| Giải mã WebM sang PCM độc lập | WAV mono 24 kHz, 4,98 giây; peak 0,524, RMS 0,0382 | [PCM verification](webrtc-live/audio-verification.json) |

Audio: [WAV](webrtc-live/oauth-voice.wav), [WebM gốc](webrtc-live/oauth-voice.webm). WebM có 32.364 byte và SHA-256 trong live result. FFmpeg báo một lỗi packet Opus khi giải mã nhưng vẫn tạo WAV có tín hiệu và đủ thời lượng; giữ [log](webrtc-live/decode.log) để kiểm tra giới hạn chất lượng artifact. Không coi phép thử này là kiểm chứng độ ổn định production.

Các process app-server và browser đều đã dừng; ephemeral auth file không tồn tại. Artifact không chứa OAuth token, account ID, SDP, ICE credentials hoặc dữ liệu micro.

## Vì sao kết luận trước khác

Probe ban đầu chỉ thay protocol version V1/V2/V3 trên cùng transport WebSocket. Lỗi auth của đường đó không đại diện cho WebRTC. Changelog chính thức ghi nhận voice WebRTC trong TUI từ 0.155.0; 0.156.0 bật voice mặc định với F8 và `/voice settings`. [Changelog](https://learn.chatgpt.com/docs/changelog).

Hai lần thử WebRTC đầu đã kết nối và nhận RTP/transcript, nhưng peer browser chưa kích hoạt playout nên không giải mã/lưu được audio. Tone loopback cục bộ cũng gặp lỗi. Thêm media element autoplay đã mute trước khi gắn stream khiến loopback và live probe cùng vượt qua. Đầu ra loa vẫn tắt. Đo tín hiệu sau giải mã thay vì suy ra thành công từ RTP bytes hay trường `totalAudioEnergy` vốn bằng 0 ngay cả ở loopback có tone.

Các artifact `webrtc-live-v3`, `webrtc-live-v3-decoded` và `webrtc-loopback` giữ kết quả trước khi sửa peer; chúng không chứng minh backend từ chối OAuth. `webrtc-live` là kết quả cuối đã kiểm chứng.

## Hướng tích hợp vào RushDino

Có thể tái sử dụng chọn profile, đọc account claims, đồng bộ refresh của `codex_image_service.rs` và cơ chế app-server cô lập của `codex_images/mod.rs`. Host có thể cung cấp external ChatGPT token qua `account/login/start` với `chatgptAuthTokens`; host chịu trách nhiệm refresh. [App Server](https://learn.chatgpt.com/docs/app-server).

Voice adapter cần tạo thread, gọi `thread/realtime/start` với `transport: {type: "webrtc", sdp}`, xử lý `thread/realtime/sdp`, transcript và stop. Runtime phải có `experimentalApi`; stable client schema hiện chưa chứa realtime methods. Audio đi qua WebRTC, không dựa vào `outputAudio/delta` của WebSocket. Guide chính thức phân biệt audio qua media track và events qua data channel. [WebRTC](https://developers.openai.com/api/docs/guides/voice-webrtc).

macOS app hiện có chat transport dạng text và chưa có microphone permission/capture/playback. Cần chọn native WebRTC hoặc peer trong web view, kết nối transcript/handoff với agent RushDino, giữ approval, project binding, cancellation và tracing. Microphone input, echo cancellation, interruption, mute, reconnect, entitlement/quota và refresh phải có E2E riêng trước khi đưa vào app. API key hoặc STT/TTS cục bộ là lựa chọn dự phòng, không phải yêu cầu bắt buộc từ kết quả này.

## Lặp lại phép thử

Cần Python 3.11+, Playwright đã cài, Chrome và Codex CLI. Máy kiểm tra dùng `/Users/kien.ha/.pyenv/versions/3.12.11/bin/python3`; có thể thay bằng Python phù hợp. Script cho phép chỉ định browser với `--browser`.

```sh
python3 scripts/research/oauth-voice-webrtc-probe.py --out docs/research/oauth-voice/webrtc-local
python3 scripts/research/oauth-voice-webrtc-probe.py --loopback --out docs/research/oauth-voice/webrtc-loopback-playout
python3 scripts/research/oauth-voice-webrtc-probe.py --live --version v3 --out docs/research/oauth-voice/webrtc-live
ffmpeg -v error -i docs/research/oauth-voice/webrtc-live/oauth-voice.webm -ac 1 -ar 24000 -c:a pcm_s16le docs/research/oauth-voice/webrtc-live/oauth-voice.wav
```

`--live` chỉ đọc OpenAI OAuth đã kết nối trong `~/.rushdino`; có thể dùng account quota. Browser profile, HOME và CODEX_HOME đều tạm; token chỉ gửi qua stdin app-server, không tới browser. Audio input là track tổng hợp im lặng; không gọi `getUserMedia`. Tắt tool/plugin, từ chối yêu cầu tool/approval/refresh ngoài phạm vi. Giới hạn một lần thử 60 giây và đóng process group/browser trong `finally`. Không chạy live lại chỉ để kiểm tra tài liệu.

## Failure modes xác định trước khi viết probe

- Schema có method nhưng thiếu experimental capability/feature hoặc protocol/model không phù hợp.
- SDP thiếu audio, Opus, ICE/DTLS/events; dừng trước khi gửi credential.
- Login/start được nhận nhưng auth, entitlement, quota, backend hoặc refresh làm negotiation thất bại.
- Nhận SDP nhưng không có ICE/DTLS/data connection; kết nối không có transcript/audio.
- RTP hoặc recorder có bytes nhưng audio im lặng/không giải mã được; kiểm chứng bằng tone loopback và PCM có tín hiệu.
- Microphone/profile của operator bị dùng, token/SDP lọt vào artifact, hoặc credential gốc bị ghi.
- Delegation/tool/approval ngoài câu tổng hợp; phải từ chối và dừng.
- Stop không được nhận, subprocess/peer còn sống sau timeout hoặc lỗi.

OAuth riêng trong `~/.codex/auth.json` không được thử: người dùng chọn chỉ nghiên cứu OAuth của RushDino. Không cần nguồn credential đó cho kết quả WebRTC thành công này.
