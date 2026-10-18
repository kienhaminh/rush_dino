# Studio: app do agent dựng, chạy trong RushDino

Ngày: 2026-10-18. Trạng thái: **đề xuất; xem [ADR 0035](../adr/0035-studios-are-sandboxed-agent-built-apps.md)**.
Chưa có code.

## Mục tiêu

Operator nói "tạo cho tôi một music studio" hoặc "một app dựng video". Agent viết
một app thật (HTML/JS/CSS) chạy bên trong RushDino; operator duyệt quyền; sau đó
hai bên cùng làm việc trong app. Operator có thể yêu cầu thêm bất cứ thứ gì, và
agent sửa code thành revision mới.

## Thành phần

```mermaid
flowchart LR
    subgraph Host[RushDino web / macOS]
        UI[Studio frame] <-->|postMessage| B[Studio bridge]
        Chat[Studio session chat]
    end
    subgraph Sandbox[iframe sandbox / WKWebView, origin riêng]
        App[App bundle của Studio]
    end
    App --- UI
    B -->|storage, project files| S[(Server: Studio store + Library)]
    B -->|state, actions| R[Agent runtime: Studio session]
    Chat --> R
    R -->|gọi Studio action| B
    R -->|tools đã cấp: bash, MCP...| T[Host tools]
```

- **Studio store**: `~/.rushdino/studios/<slug>/` chứa `revisions/<n>/`
  (`studio.json` và `app/`) cùng `data/` là storage riêng của Studio. SQLite giữ
  revision, hash, bộ quyền, người duyệt.
- **Frame**: web dùng `<iframe sandbox="allow-scripts">` (không có
  `allow-same-origin`); macOS dùng WKWebView với scheme `rushdino-studio://` và
  `WKWebsiteDataStore.nonPersistent()`. Server phục vụ document kèm CSP riêng
  theo Studio.
- **Bridge**: SDK nhỏ `rushdino.studio.*` được nhúng vào bundle. Host kiểm tra
  mọi message theo quyền của revision đang chạy.
- **Studio session**: mỗi cặp Studio + Project (hoặc Studio không gắn Project)
  có một conversation riêng. Main chọn teammates theo mission như ADR 0026.

## Manifest mẫu

```json
{
  "schema": 1,
  "name": "Music studio",
  "entry": "app/index.html",
  "permissions": {
    "storage": true,
    "projectFiles": "readwrite",
    "agent": true,
    "network": ["cdn.jsdelivr.net"],
    "sessionTools": ["bash"],
    "mcp": ["audio-tools"]
  },
  "actions": [
    { "name": "addTrack", "input": { "type": "object", "properties": { "name": { "type": "string" } } } },
    { "name": "setTempo", "input": { "type": "object", "properties": { "bpm": { "type": "number" } } } }
  ],
  "instructions": "Mỗi bài hát là một thư mục trong songs/. Luôn hỏi tempo và key trước khi viết phần mới."
}
```

Một video studio có cùng cấu trúc: app dùng `<video>` và ffmpeg.wasm để xem trước;
render cuối do agent chạy ffmpeg trên host qua `sessionTools: ["bash"]`.

## Bridge v1

| Gọi từ app | Quyền | Ghi chú |
| --- | --- | --- |
| `storage.get/set/list` | `storage` | Chỉ trong `data/` của Studio, có giới hạn dung lượng |
| `files.read/write/list` | `projectFiles` | Chỉ trong Project đang gắn; ghi vào thư mục managed |
| `agent.send(text)` | `agent` | Admit một Run bình thường trong Studio session |
| `agent.onMessage` | `agent` | Nhận kết quả và tiến trình của session |
| `state.publish(summary)` | luôn có | Bản tóm tắt có giới hạn, agent đọc được |
| `actions.handle(name, fn)` | khai báo trong `actions` | Agent gọi qua tool `studio_action` |

App không gọi được `/api/*`: origin opaque gửi `Origin: null` nên bị Host/Origin
check từ chối. App cũng không có network ngoài các domain trong allowlist đã duyệt.

## Vòng đời revision

```mermaid
stateDiagram-v2
    [*] --> Draft: agent tạo hoặc sửa code
    Draft --> Active: quyền không đổi hoặc hẹp hơn
    Draft --> AwaitingApproval: quyền rộng hơn
    AwaitingApproval --> Active: operator approve
    AwaitingApproval --> Rejected: operator reject
    Active --> Superseded: revision mới active
    Superseded --> Active: rollback
```

- Agent viết code qua tool `studio` (`create`, `write_file`, `publish`, `rollback`).
  `publish` kiểm tra manifest, tính hash và tạo revision.
- Studio đang mở sẽ tự reload khi có revision active mới; state của app nằm
  trong `storage` nên vẫn còn sau khi reload.
- Thẻ duyệt hiển thị phần diff quyền: domain mới, tool mới, quyền ghi file mới.

## Pair working

1. Operator mở Music studio và gắn Project "Album 2027".
2. App publish state: danh sách track, tempo, key.
3. Operator chat "thêm một track bass theo nhịp 4/4": Run trong Studio session.
4. Agent đọc state, gọi `addTrack({name:"Bass"})`, rồi ghi `songs/a/bass.mid`
   qua file tools của Project; app nhận thay đổi và cập nhật ngay.
5. Operator: "thêm nút export WAV". Agent sửa code, publish revision mới với
   quyền không đổi, và app reload với nút mới.

## Dữ liệu dự kiến

- `studios`: `id`, `slug`, `name`, `active_revision`, `created_at`.
- `studio_revisions`: `studio_id`, `revision`, `status`, `manifest` JSON,
  `bundle_hash`, `permissions_hash`, `approved_by`, `approved_at`, `created_by_run`.
- `studio_sessions`: `studio_id`, `project_id` (nullable), `conversation_id`.
- Run lưu `studio_revision` để trace biết run chạy với quyền nào.

Đọc [docs/schema.md](../schema.md) trước khi viết migration.

## Các slice

1. **Store và frame.** Bảng, file store, document server với CSP theo Studio,
   iframe sandbox trên web, một Studio mẫu viết tay. Sidebar có mục Studios.
2. **Authoring.** Tool `studio`, revision, thẻ duyệt quyền, rollback, reload.
3. **Bridge v1.** Storage, Project files, `agent.send`, state, Studio actions và
   tool `studio_action` trong Studio session.
4. **macOS.** WKWebView với scheme handler và bridge giống web.
5. **Network allowlist, session tools, export/import.**

Ngoài phạm vi v1: marketplace, ký gói, nhiều người dùng cùng lúc, app chạy nền
khi đã đóng.

## Câu hỏi mở

- Giới hạn dung lượng bundle và storage cho mỗi Studio là bao nhiêu?
- Studio action nên tự chạy luôn, hay có thể được đánh dấu "cần operator xác
  nhận" (ví dụ xoá track)?
- Khi đóng app giữa lúc agent đang gọi action thì trả `unavailable` cho agent
  hay chờ app mở lại?
- Studio có hiện trên Telegram không (chỉ tóm tắt state), hay chỉ web và macOS?
