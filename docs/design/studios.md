# Studio: app do agent dựng, chạy trong RushDino

Ngày: 2026-10-18. Trạng thái: **đã chấp nhận, đang triển khai; xem [ADR 0035](../adr/0035-studios-are-sandboxed-agent-built-apps.md)**.
Slice 1, 2, 3 (cả Project files) và phần frame của slice 4 đã có code (xem
[Đã triển khai](#đã-triển-khai)); bridge trên macOS và export/import chưa có.

## Mục tiêu

Operator nói "tạo cho tôi một music studio" hoặc "một app dựng video". Agent viết
một app thật (HTML/JS/CSS) chạy bên trong RushDino; operator duyệt quyền; sau đó
hai bên cùng làm việc trong app. Operator có thể yêu cầu thêm bất cứ thứ gì, và
agent sửa code thành revision mới.

## Đã triển khai

- **Store**: [`crates/agent/src/studios`](../../crates/agent/src/studios). Mỗi
  revision là một thư mục `studios/<id>/revisions/<n>/` trong RushDino home, bảng
  `studios` và `studio_revisions` (xem [schema](../schema/studios.md)). Publish lấy file
  của revision mới nhất rồi đè/xoá theo yêu cầu, kiểm tra manifest và giới hạn
  (200 file, 1 MiB mỗi file, 4 MiB mỗi bundle), rồi ghi revision mới trong một
  transaction `BEGIN IMMEDIATE`.
- **Quyền**: `approved_permissions_json` chỉ tăng. Revision nằm trong bộ đã duyệt
  thì `ready` và chạy ngay; rộng hơn thì `awaiting_approval`. Revision `ready`
  mới, dù do publish hay approve, reject mọi revision cũ hơn còn chờ duyệt, nên
  revision chờ duyệt luôn mới hơn revision đang chạy. Approve lấy hợp hai bộ và
  kích hoạt revision. Reject giữ nguyên. Rollback kích hoạt bất kỳ revision `ready` nào. Chỉ revision `ready`
  được phục vụ.
- **API** (operator, HMAC): `GET /api/studios`, `GET|DELETE /api/studios/:id`,
  `POST /api/studios/:id/revisions`, `POST .../revisions/:n/decision`,
  `POST .../revisions/:n/activate`, `GET .../revisions/:n/files/*path`.
- **Frame**: cả Rust web host và gateway Bun phục vụ
  `/studio-frame/<id>/<n>/<key>/<path>` từ route file ở trên. `<key>` là
  `frameKey` trong `GET /api/studios/:id`, một HMAC theo revision active với
  khoá ngẫu nhiên của mỗi lần chạy server; host chuyển nó qua header nội bộ
  `x-rushdino-studio-frame-key` và route file trả 404 khi sai, nên trang khác
  không nạp được file Studio. Mỗi file mang CSP của
  revision qua header nội bộ `x-rushdino-studio-csp`; host áp dụng rồi xoá header:

  ```
  sandbox allow-scripts; default-src 'none'; script-src 'self' 'unsafe-inline' <hosts>;
  style-src 'self' 'unsafe-inline' <hosts>; img-src 'self' data: blob: <hosts>;
  media-src 'self' data: blob: <hosts>; font-src 'self' data: <hosts>;
  connect-src <hosts hoặc 'none'>; worker-src blob:; frame-src 'none';
  base-uri 'none'; form-action 'none'; frame-ancestors 'self'
  ```

  Chỉ thị `sandbox` khiến document có origin opaque cả khi bị mở trực tiếp, nên
  code của Studio không bao giờ chạy trong origin của app. Route frame chỉ nhận
  GET/HEAD với `Origin` rỗng, `null` hoặc cùng origin. Cả route frame và route
  file đều từ chối `Sec-Fetch-Dest: document` để Studio chỉ chạy trong frame
  của shell;
  `/api/*` vẫn từ chối origin `null`. Phản hồi frame có
  `Access-Control-Allow-Origin: *` để module script chạy được từ origin opaque.
  Phản hồi không có policy nhận `sandbox; default-src 'none'`.
- **Web**: trang Studios (`/studios`) và trang Studio (`/studios/:id`) với
  `<iframe sandbox="allow-scripts">`, thẻ duyệt quyền, danh sách revision,
  rollback và xoá. Trang làm mới mỗi 4 giây để nạp revision mới.
- **macOS**: trang Studios và trang Studio trong app native
  ([`StudiosView`](../../macos/Sources/RushDinoMac/Views/StudiosView.swift)) có cùng
  thẻ duyệt quyền, danh sách revision, rollback và xoá. Như web, trang Studio
  làm mới mỗi 4 giây; danh sách Studios chỉ nạp khi mở. Lỗi của một thao tác
  giữ nguyên tới thao tác kế tiếp và không theo sang Studio khác.
  [`StudioFrame`](../../macos/Sources/RushDinoMac/Views/StudioFrame.swift) là
  WKWebView với `WKWebsiteDataStore.nonPersistent()` và scheme
  `rushdino-studio://<id>/<n>/<path>`. Scheme handler chỉ phục vụ đúng revision
  của frame, lấy file qua route file đã ký và trả `x-rushdino-studio-csp` làm
  `Content-Security-Policy` (thiếu policy thì `sandbox; default-src 'none'`).
  Frame chỉ điều hướng trong revision đó và không mở cửa sổ mới.
  `./scripts/build-and-run.sh studio-smoke` publish một Studio mẫu lên server
  thật, approve domain của nó, publish revision 2 rồi rollback về 1, mở trang
  Studio và kiểm tra từ bên trong frame: script chạy, origin opaque, không
  storage/cookie, fetch tới `/api/*` và host chưa duyệt bị CSP chặn, file của
  revision 2 (CSP cho phép) bị scheme handler từ chối, điều hướng ra ngoài bị
  huỷ và entry không phục vụ được hiện thông báo lỗi; kết quả ở
  `dist/studio-smoke/`.
- **Tool `studio`** cho agent: `list`, `get`, `read`, `publish`, `rollback`.
  Agent đọc được revision đang chờ duyệt của chính mình; approve/reject và xoá
  chỉ operator làm được. Tác giả ghi là `agent:<actor>`. Tool bị chặn trong
  Workflow session và Trial.
- **Bridge v1** (slice 3): SDK `rushdino-bridge.js` do store phục vụ cạnh mọi
  revision `ready` (bundle không được chứa file cùng tên). Trang host
  ([`useStudioBridge`](../../web/src/features/studios/useStudioBridge.ts)) chỉ
  nhận message có `event.source === frame.contentWindow` và origin `null`, đúng
  khoá, id tăng dần, tối đa 600 KiB (riêng nội dung `files.write` tính
  theo byte UTF-8, tối đa 1 MiB; request quá cỡ nhận lỗi, không bị bỏ im), rồi gọi API với revision của frame; server
  kiểm tra quyền lần nữa. Protocol: app gửi `{rushdinoStudio:1, id, doc,
  method, params}`, host trả `{rushdinoStudio:1, re, doc, ok, result|error}` và
  đẩy sự kiện `{rushdinoStudio:1, event: "action"|"agent.message", doc, data}`.
  `doc` là token ngẫu nhiên của từng document; SDK bỏ qua phản hồi và sự kiện
  mang token khác.
- **Storage**: `studios/<id>/data/<key>`, khoá là một đoạn `[A-Za-z0-9._-]`
  (không bắt đầu bằng `.`, tối đa 128 ký tự), mỗi giá trị JSON tối đa 512 KiB,
  cả Studio tối đa 8 MiB. Ghi qua file tạm rồi rename; `null` xoá khoá.
- **Project files**: `permissions.projectFiles` là `"read"` hoặc
  `"readwrite"`; thứ tự không có < `read` < `readwrite`, nên lên `readwrite`
  cũng phải chờ duyệt. `files.list/read/write` chỉ chạy trong session gắn
  Project (session không gắn Project bị từ chối với `studio_session_unbound`) và
  chỉ trong managed folder `projects/<id>/library/` của Project đó, không chạm
  linked folder; managed folder hay thư mục cha nào là symlink thì bị từ chối.
  Đường dẫn đi qua `WorkspaceRoot` (từng đoạn, `O_NOFOLLOW`): `..`,
  đường tuyệt đối, symlink, `.git`, `.env*` bị từ chối. Chỉ văn bản UTF-8, tối đa
  1 MiB mỗi file; danh sách tối đa 2.000 mục (`truncated`). Ghi là atomic (file
  tạm rồi rename, so digest lúc áp dụng). `files.write(path, text,
  {baseDigest})` chỉ ghi khi file vẫn mang digest đã `read`, nếu không (kể cả
  khi file đã bị xoá) trả 409 `studio_project_file_changed` kèm digest hiện tại
  nếu biết; không có `baseDigest` thì ghi đè (thử lại một lần nếu đua). Spec đã
  duyệt và `uploads/` chỉ đọc (`studio_project_file_read_only`), như với file
  tools của agent; tên thư mục được so sau khi fold hoa thường Unicode như APFS
  (`ſpecs` là `specs`). Ghi chưa tạo document version vì Library chưa có bảng đó (ADR 0011).
- **Studio session**: bảng `studio_sessions`, một conversation (`source =
  'studio'`) cho mỗi Studio + Project hoặc Studio không gắn Project. State
  publish tối đa 16 KiB, lưu trên session. Session không gắn Project chạy
  message thành Run trong lane của chính nó. Session gắn Project gửi message
  thành Project request (ADR 0026): Main điều phối trong session
  `project-main-<projectId>` (dùng chung với request từ Main chat của Project đó)
  và chọn teammate; Studio session là root chat, nên Main, teammate được
  delegate đồng bộ, câu hỏi và kết quả tổng hợp đều về session. Session không
  nhận lời xác nhận "Main is coordinating…", nên app nghe đúng một câu trả lời
  cho mỗi message. Mỗi session chỉ có một request mở, tới khi câu trả lời được
  giao (biên nhận `project_result_messages`, còn nguyên sau khi reset session);
  message thứ hai bị từ chối `409`. Trong lúc đó `activeRun` của conversation
  là run của Main, theo cùng điều kiện. Lane của Main dùng chung cho mọi nguồn
  nên không chứa câu trả lời đã giao cho session; Main nhận thêm tối đa 10 lượt
  gần nhất của Studio session (mỗi lượt cắt ở 2.000 ký tự) trong ngữ cảnh. Chỉ route Studio tạo được request này: `/api/runs` và WS
  không admit Run hay Project request vào session gắn Project.
- **Studio action**: tool `studio_action` (`list`, `call`) chỉ chạy trong Studio
  session, kể cả khi session là root chat của Run (Project Main và teammate).
  `call` chỉ nhận action có trong manifest đang chạy. Mỗi trang đang
  mở poll mỗi giây với host id riêng (`?host=`) và claim lời gọi chưa ai nhận;
  hai tab cùng Studio và Project dùng chung session. Trang rời session (unmount,
  đổi Project) hoặc bị ẩn (`pagehide`, gửi bằng `fetch` keepalive) thì báo
  `DELETE .../actions?host=`: lời gọi trang đó đã claim nhận ngay
  `studio_unavailable`, lời gọi chưa ai claim chỉ hỏng khi không còn trang nào
  mở. Trong 75 giây sau lệnh đóng, host đó không mở lại session được, kể cả
  bởi lần poll đến sau lệnh đóng; việc ghi nhớ này tính riêng cho từng
  conversation.
  Trang hiện lại (`pageshow`) poll tiếp với host id mới và bỏ mọi lời gọi cũ
  đang xếp hàng. Trang mất đi mà không báo được coi là đóng sau 75 giây không
  poll. Trang mở từ trước khi có host id (không gửi `host`) dùng chung host
  `legacy-page`; host này không bị ghi nhớ là đã đóng, nên riêng các trang đó
  vẫn có race poll/close cũ. App không trả lời
  trong 60 giây cũng nhận `studio_unavailable`. Kết quả tối đa 64 KiB, lỗi của
  app cắt còn 2000 ký tự. Run bị huỷ thì lời gọi của nó bị bỏ.
- **Vòng đời bridge**: mỗi document trong frame mở bằng `bridge.ready` (id 1)
  và báo `bridge.closing` khi `pagehide`. Lúc đó action document đang giữ bị
  báo lỗi ngay, action mới được giữ tới `bridge.ready` kế tiếp, SDK reject các
  request đang chờ và bỏ action đang đợi handler. Request gửi sau đó, như lệnh
  `storage.set` trong `pagehide` của chính app, vẫn được xử lý. Document mới
  bắt đầu chuỗi id mới và nhận các action được giữ; phản hồi trễ của document
  cũ không tới nó. Cùng document được khôi phục từ back/forward cache thì gửi
  lại `bridge.ready` và mở tiếp. Mỗi action mang id của `bridge.ready` đã mở
  document khi host gửi nó; SDK bỏ action của lần mở trước, vì host đã báo
  lỗi lời gọi đó. Frame được key theo revision và session, nên đổi Project là nạp
  lại app. Action tới trước khi app gọi `actions.handle(name)` được giữ tối đa
  10 giây. Câu hỏi `request_user_input` của agent hiện ngay trong tab Session.
- **API bridge** (operator, HMAC): `GET .../storage?revision=n`,
  `GET|PUT .../storage/:key`, `POST .../sessions`, `PUT .../sessions/:c/state`,
  `POST .../sessions/:c/messages`, `GET|DELETE .../sessions/:c/actions?host=`,
  `POST .../sessions/:c/actions/:call`, `GET .../sessions/:c/files?revision=n`,
  `GET|PUT .../sessions/:c/files/*path` (PUT nhận nội dung thô,
  `?revision=n[&baseDigest=…]`).
- **Web**: trang Studio có tab Session (chọn Project, chat của session, trạng
  thái bridge) và Revisions. Thẻ duyệt hiện cả quyền bridge. Đổi Project thì
  frame nạp lại trong session mới, nên `ready()` luôn báo đúng Project.
- **Không bí mật**: bundle là code đọc được bởi trang local bất kỳ có quyền gọi
  web host, giống asset của panel. Đừng để agent đặt secret vào Studio.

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

- **Studio store**: `~/.rushdino/studios/<slug>/revisions/<n>/` chứa bundle của
  revision, gồm `studio.json` và các file của app. SQLite giữ revision, hash, bộ
  quyền, người duyệt. Storage `data/` riêng của Studio đến ở slice 3.
- **Frame**: web dùng `<iframe sandbox="allow-scripts">` (không có
  `allow-same-origin`); macOS dùng WKWebView với scheme `rushdino-studio://` và
  `WKWebsiteDataStore.nonPersistent()`. Server phục vụ document kèm CSP riêng
  theo Studio.
- **Bridge**: SDK nhỏ `rushdino.studio.*` được nhúng vào bundle. Host kiểm tra
  mọi message theo quyền của revision đang chạy.
- **Studio session**: mỗi cặp Studio + Project (hoặc Studio không gắn Project)
  có một conversation riêng. Main chọn teammates theo mission như ADR 0026.

## Manifest

v1 chỉ nhận đúng các trường dưới đây; trường lạ bị từ chối
(`deny_unknown_fields`):

```json
{
  "schema": 1,
  "name": "Music studio",
  "description": "Một studio nhỏ để phác nhạc",
  "entry": "index.html",
  "permissions": { "network": ["cdn.jsdelivr.net"] }
}
```

Slice 3 nhận thêm `permissions.storage`, `permissions.agent` (bool, mặc định
`false`, bật lên là mở rộng quyền nên phải chờ duyệt) và `actions` (tối đa 40;
tên bắt đầu bằng chữ, gồm chữ, số, `_`, `-`, tối đa 64 ký tự; `input` là JSON
Schema kiểu object, tối đa 8 KiB). Khai báo action không cần duyệt.
`permissions.projectFiles` (`"read"` | `"readwrite"`) cũng đã được nhận. Các khóa
còn lại dưới đây vẫn chưa được nhận:

```json
{
  "permissions": {
    "storage": true,
    "projectFiles": "readwrite",
    "agent": true,
    "sessionTools": ["bash"],
    "mcp": ["audio-tools"]
  },
  "actions": [
    { "name": "addTrack", "input": { "type": "object", "properties": { "name": { "type": "string" } } } }
  ],
  "instructions": "Mỗi bài hát là một thư mục trong songs/."
}
```

Một video studio có cùng cấu trúc: app dùng `<video>` và ffmpeg.wasm để xem trước;
render cuối do agent chạy ffmpeg trên host qua `sessionTools: ["bash"]`.

## Bridge v1

| Gọi từ app | Quyền | Ghi chú |
| --- | --- | --- |
| `ready()` | luôn có | Trả studio, revision, quyền, action, Project đang gắn |
| `storage.get/set/list` | `storage` | Chỉ trong `data/` của Studio, 8 MiB mỗi Studio |
| `files.list/read` | `projectFiles` | Managed folder của Project gắn với session; văn bản UTF-8, 1 MiB |
| `files.write(path, text, {baseDigest}?)` | `projectFiles: "readwrite"` | Atomic; `baseDigest` cũ → 409; Spec đã duyệt và `uploads/` chỉ đọc |
| `agent.send(text)` | `agent` | Admit một Run trong Studio session, hoặc Project request qua Main nếu session gắn Project; tối đa 8000 ký tự |
| `agent.onMessage` | `agent` | Nhận các tin trả lời có nội dung của agent (chưa có tiến trình) |
| `state.publish(summary)` | luôn có | Bản tóm tắt có giới hạn, agent đọc được |
| `actions.handle(name, fn)` | khai báo trong `actions` | Agent gọi qua tool `studio_action`; kết quả tối đa 64 KiB |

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

- Agent viết code qua tool `studio` (`list`, `get`, `read`, `publish`, `rollback`).
  `publish` kiểm tra manifest, tính hash và tạo revision.
- Studio đang mở sẽ tự reload khi có revision active mới; state của app nằm
  trong `storage` nên vẫn còn sau khi reload.
- Thẻ duyệt hiển thị phần diff quyền: domain mới, tool mới, quyền ghi file mới.

## Pair working

1. Operator mở Music studio và gắn Project "Album 2027".
2. App publish state: danh sách track, tempo, key.
3. Operator chat "thêm một track bass theo nhịp 4/4": Run trong Studio session.
4. Agent đọc state, gọi `addTrack({name:"Bass"})`, rồi ghi `songs/a/bass.md`
   qua file tools của Project; app đọc lại bằng `files.read` và cập nhật.
5. Operator: "thêm nút export WAV". Agent sửa code, publish revision mới với
   quyền không đổi, và app reload với nút mới.

## Dữ liệu

- `studios`: `id`, `name`, `active_revision`, `approved_permissions_json`,
  `created_at`, `updated_at`.
- `studio_revisions`: `studio_id`, `revision`, `status`, `manifest_json`,
  `permissions_json`, `bundle_hash`, `file_count`, `byte_size`, `author`,
  `decided_by`, `decided_at`, `created_at`.
- `studio_sessions`: `conversation_id` (khoá chính), `studio_id`, `project_id`
  nullable (unique theo Studio + Project, và một session không gắn Project mỗi
  Studio), `state_json`, `state_revision`, `state_updated_at`, `created_at`.
  Xoá Studio hoặc Project thì xoá session nhưng giữ conversation làm lịch sử.
- Chưa có: Run lưu `studio_revision`.

Đọc [docs/schema.md](../schema.md) trước khi viết migration.

## Các slice

1. **Store và frame** (xong). Bảng, file store, document server với CSP theo Studio,
   iframe sandbox trên web. Sidebar có mục Studios.
2. **Authoring** (xong). Tool `studio`, revision, thẻ duyệt quyền, rollback, reload.
3. **Bridge v1** (xong). Storage, `agent.send`, state, Studio actions và tool
   `studio_action` trong Studio session, Project files trong managed folder.
4. **macOS.** WKWebView với scheme handler (xong); bridge trên macOS chưa có.
5. **Network allowlist, session tools, export/import.**

Ngoài phạm vi v1: marketplace, ký gói, nhiều người dùng cùng lúc, app chạy nền
khi đã đóng.

## Câu hỏi mở

- Studio action nên tự chạy luôn, hay có thể được đánh dấu "cần operator xác
  nhận" (ví dụ xoá track)? v1 tự chạy luôn.
- Studio có hiện trên Telegram không (chỉ tóm tắt state), hay chỉ web và macOS?
