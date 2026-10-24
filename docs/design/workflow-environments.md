# Môi trường chạy thử cho từng Workflow run

Ngày: 2026-10-18. Trạng thái: **đợt 0–4 đã triển khai; đợt 5 (mở rộng) chưa làm** (hướng chính đã chốt ở cuối tài liệu). Đợt 0 (spike) và đợt 1 (runtime): `rushdino env` và `/api/environments` tạo worktree có branch, lưu Environment trong bảng `workflow_environments`, chạy setup dưới shell fence và chạy service như launch `service` của Supervisor (`Network::HttpsAndLoopback`, không deadline, mỗi service một domain), dọn service mồ côi khi server khởi động lại, và định tuyến `*.localhost` qua listener web (`shared`) hoặc proxy riêng cổng 28849 (`dedicated`). Environment chạy service bằng Supervisor bất kể `commands.process.enabled`, nên cần macOS 26 trên Apple silicon và `rushdino-supervisor` đã ký. Đợt 2 (Workflow) đã triển khai: graph v3 có hàm `environment.create|probe|release` và session làm việc trong worktree theo environment ID (thư mục Project đóng với shell của nó); v4 có scope lệnh `environment.*` (`environment.read` cho validator, `environment.manage` cho script) và `coding_agent.run` nhận `environmentId` cùng biến `RUSHDINO_ENV_*`; repo RushDino có `.rushdino/environment.toml` của chính nó; template Delivery của Software Factory tạo Environment thay vì tự `git worktree add`. Đợt 3 (dữ liệu) đã triển khai: `[data] strategy = "sqlite-copy"` chép file SQLite của repo vào worktree bằng `VACUUM INTO` (đọc nguồn read-only); `"postgres-template"` chạy `createdb -T <source> rushdino_env_<id>` trên Postgres loopback của `DATABASE_ADMIN_URL` (biến môi trường của server) và đưa URL vào `DATABASE_URL` (đổi tên bằng `url_env`) cùng `RUSHDINO_ENV_DATABASE_URL`; `remove` (cả collector) chạy `dropdb --if-exists` trước khi xóa worktree và giữ Environment nếu drop lỗi; `seed` là lệnh shell chạy một lần sau setup; setup và seed chỉ nhận PATH/HOME/… cùng biến `RUSHDINO_ENV_*`, không nhận biến của server. Đợt 4 (UI) đã triển khai: Task detail có thẻ **Prototype** (trạng thái, URL, commit và base, log service, Start/Stop/Restart, cảnh báo stale/worktree bẩn) và hộp thoại bàn giao qua `GET|POST /api/environments/:id/handoff` (chỉ operator): tạo PR **draft** bằng `gh` (không có `gh` thì push và trả compare URL), merge cục bộ, hoặc bỏ; merge và bỏ đưa Environment về `handed_off`/`discarded`, dọn worktree và DB nhưng giữ dòng 30 ngày làm dấu vết. Giới hạn còn lại nằm trong [tech-debt](../tech-debt.md#runnable-environments).

Mục tiêu: khi giao một yêu cầu, ngoài diff/PR, người dùng nhận được một **bản
prototype chạy độc lập** — mở URL, bấm thử bằng tay, rồi quyết định nhận, sửa
tiếp hay bỏ. Giống quy trình thật: mỗi nhánh tính năng có môi trường review
riêng, không đụng checkout và dữ liệu đang dùng.

Tài liệu này hiện thực hóa hàng **Workspace** và bước "Checkout riêng từ base
commit" trong [Software Factory](software-factory-workflow.md), dùng chung ràng
buộc scope/evidence của [phạm vi thực thi](workflow-execution-scopes.md) và
[script workflow runtime](workflow-scripts.md).

## Kết luận khuyến nghị

Thêm một thực thể mới **Environment** thuộc Task phase, sống lâu hơn Workflow
run tạo ra nó. Một Environment gồm bốn lớp, bật dần theo nhu cầu:

1. **Mã nguồn**: git worktree riêng trên branch riêng, từ base commit đã ghi.
2. **Tiến trình**: các service dài hạn (dev server, worker) do Supervisor quản lý
   theo nhóm, không bị giết khi run kết thúc.
3. **Truy cập**: port do server cấp, URL ổn định
   `http://<env>.<project>.localhost:<proxy>` qua reverse proxy của RushDino.
4. **Dữ liệu**: chiến lược dữ liệu khai báo rõ (bản sao SQLite, database
   Postgres riêng, branch Supabase/Neon, hoặc không có).

Cách khai báo môi trường nằm trong repo (một file cam kết), runtime chịu trách
nhiệm cấp phát, theo dõi và dọn dẹp. Container/microVM là lựa chọn bổ sung về
sau, không phải mặc định.

## Bối cảnh: RushDino hiện có gì

| Khả năng | Hiện trạng | Hệ quả |
| --- | --- | --- |
| Coding agent trong Workflow | `coding_agent.run` chỉ nhận ID `project_folders` ([process/mod.rs](../../crates/server/src/commands/process/mod.rs) `resolve`); mặc định là folder đầu tiên của Project | Agent **sửa trực tiếp folder của người dùng** |
| Workspace cô lập | `workspace.isolate` copy byte HEAD + thay đổi đã chọn vào `<data>/command-workspaces/iws_*/tree`, không có `.git` ([isolate.rs](../../crates/server/src/commands/workspace/isolate.rs)); `integrate` áp diff ba chiều ([integrate.rs](../../crates/server/src/commands/workspace/integrate.rs)) | Không có branch/commit để làm PR; không bao giờ được dọn; không có trong `WORKFLOW_CAPABILITIES` ([workflow.rs](../../crates/server/src/commands/workflow.rs)) |
| Fork có git | Trials dùng `clonefile` APFS, fallback `git worktree add --detach`, có `worktree prune` ([workspace_fork/fork.rs](../../crates/agent/src/workspace_fork/fork.rs), [ADR 0007](../adr/0007-operator-side-by-side-trials.md)) | Nền tảng gần nhất để tái sử dụng |
| Tiến trình | `exec.process` chạy với `Network::None`, timeout mặc định 5 phút, tối đa 30 phút, kẹp theo deadline task; coding agent bị `killpg` khi run xong | **Không thứ gì phục vụ prototype sau khi run kết thúc** |
| Mạng loopback | `Network::HttpsAndLoopback` đã có: bind/inbound/outbound `localhost:*` ([confinement.rs](../../crates/security/src/confinement.rs)) | Đủ cho dev server cục bộ; hiện chỉ worker ảnh dùng |
| Folder được ghi | `writable_folder` từ chối thư mục ẩn dưới home ([coding_agents/folders.rs](../../crates/server/src/coding_agents/folders.rs)); `allowed_cwd` từ chối runtime home | Worktree đặt trong `~/.rushdino` hoặc `.worktrees` sẽ bị từ chối — **blocker** cần quyết định |
| Project | `projects.path` + `project_folders`; không có `base_branch` hay ràng buộc git trong code | Base branch chỉ nằm trong instructions của template factory |
| Web listener | Server phục vụ web trên `127.0.0.1:28848`, publish qua `tailscale serve` ([ADR 0031](../adr/0031-server-hosts-the-browser-workspace.md)) | Có sẵn chỗ gắn reverse proxy và đường thử trên điện thoại |

Tech debt liên quan: fence không chặn mạng/đọc `~/.ssh`, `sandbox-exec` đã
deprecated, cache package ngoài `HOME_CACHES` lỗi lần ghi đầu, kiểm tra trong
nested sandbox của factory bị giới hạn ([tech-debt.md](../tech-debt.md)).

## Các sản phẩm khác làm thế nào

Ký hiệu: **[V]** đã đối chiếu tài liệu gốc, **[S]** nguồn thứ cấp/blog vendor.

| Sản phẩm | Đơn vị cô lập | Khai báo | Người dùng thử bằng cách nào |
| --- | --- | --- | --- |
| Claude Code Desktop | git worktree mỗi session; `.worktreeinclude` copy file bị ignore như `.env` [V] | `.claude/launch.json`: lệnh, `cwd`, `port`, `env`, `autoPort` [V] | Browser pane; `autoPort` cấp port trống qua `PORT` [V] |
| Claude Code cloud | VM mỗi session [V] | Setup script, snapshot filesystem; SessionStart hook bật service [V] | Không có preview trực tiếp [V] |
| Conductor | worktree + branch mỗi workspace [V] | `conductor.json`: setup/run/archive script [V] | `CONDUCTOR_PORT` cấp một dải 10 port [S] |
| Cursor cloud agents | VM mỗi agent [V] | `.cursor/environment.json`: `install` (idempotent), `start` (detached), `terminals` [S] | Agent tự dùng app và quay video; người dùng takeover desktop [V] |
| Codex cloud / Jules / Copilot | container, VM, runner Actions [V] | setup script, snapshot; `copilot-setup-steps.yml` có `services:` cho DB [V] | Chỉ diff/PR, không preview [V] |
| Sculptor (Imbue) | container theo devcontainer [V] | `devcontainer.json` [V] | "Pairing mode" đồng bộ branch của agent về checkout của người dùng [V] |
| v0 / Bolt | Firecracker microVM; WebContainers trong trình duyệt [V] | do agent quản lý | Preview URL trực tiếp [V] |
| Replit Agent | workspace cloud | do agent quản lý | Preview; **tách bắt buộc DB dev/prod** sau sự cố agent xóa bảng tháng 7/2025 [V] |
| Heroku/Render/Railway | app/môi trường mỗi PR [V] | `app.json` `postdeploy` seed; `expireAfterDays` [V] | URL riêng, tự xóa khi PR đóng [V] |
| Neon / Supabase | branch database copy-on-write [V] | migrations + `seed.sql` [V] | credentials riêng mỗi branch [V] |
| portless (Vercel Labs) | — | — | `https://name.localhost`, port động, nhận diện worktree làm subdomain [S] |

Nguồn: [Claude Desktop](https://code.claude.com/docs/en/desktop),
[Claude cloud](https://code.claude.com/docs/en/cloud-environments),
[Conductor](https://docs.conductor.build/core/scripts),
[Cursor](https://cursor.com/blog/agent-computer-use),
[Copilot](https://docs.github.com/en/copilot/how-tos/copilot-on-github/customize-copilot/customize-cloud-agent/customize-the-agent-environment),
[Sculptor](https://docs.imbue.com/features/pairing-mode),
[Replit](https://docs.replit.com/features/version-control/checkpoints-and-rollbacks),
[Render](https://render.com/docs/blueprint-spec),
[Neon](https://neon.com/guides/branch-per-pr-vs-staging-database),
[Supabase](https://supabase.com/docs/guides/deployment/branching/working-with-branches),
[portless](https://github.com/vercel-labs/portless).

Bài học chung:

1. **Phân lớp thay vì một VM lớn.** Worktree + cấp port/hostname + namespace dữ
   liệu là mặc định phổ biến cho máy cục bộ; container/microVM chỉ khi cần.
2. **Khai báo trong repo, tách pha**: setup (chặn, idempotent, được dùng mạng và
   secret) → start (detached, dài hạn) → teardown.
3. **Runtime cấp port, repo không tự chọn port.** Thêm hostname ổn định phía trên.
4. **Dữ liệu là phần khó nhất** và phải là lựa chọn tường minh.
5. **Snapshot file, không snapshot tiến trình**: cache kết quả setup theo hash
   lockfile/script, khởi động lại service mỗi lần resume.
6. **Vòng đời cần TTL và GC tường minh**, theo dõi process group để dọn chắc chắn.
7. **Người dùng thử được mà không cần checkout**: URL sống, bằng chứng do agent
   ghi (ảnh/video), và đường "takeover" (mở trong IDE/terminal).

## Thiết kế đề xuất

### 1. Đơn vị cô lập: git worktree do runtime sở hữu

Tái sử dụng `workspace_fork` (clonefile → `git worktree add`) nhưng tạo
**branch có tên** `rushdino/<task-slug>-<env-id>` từ `base_commit` đã ghi, thay
vì detached HEAD. Lý do chọn worktree thay vì `iws_`: prototype cần danh tính
git (branch, base commit, diff, commit, PR) và cần chạy được `npm install`,
build, test giống checkout thật.

Vị trí (đã chốt): **trong working folder của Project**, tại
`<project-folder>/.rushdino/worktrees/<env-id>`.

- Runtime đảm bảo `.rushdino/worktrees/` nằm trong `.git/info/exclude` của repo
  nguồn (không sửa `.gitignore` của người dùng), để worktree không hiện thành
  file chưa track.
- `writable_folder` đang từ chối mọi thành phần ẩn dưới home, nên `.rushdino`
  sẽ bị từ chối. Nới luật bằng **allowlist theo Environment**: chỉ chấp nhận
  đúng `worktree_path` của một Environment `ready`/`provisioning` thuộc cùng
  Project, đã canonicalize; không chấp nhận theo prefix `.rushdino`.
- Fence của coding agent và service chỉ được ghi trong worktree đó (cộng cache
  được phép), không ghi lên folder Project cha.
- Công cụ quét file của Project (Library, document tree, search index) phải bỏ
  qua `.rushdino/worktrees/` để không index trùng.

`ProcessService::resolve` và `coding_agent.run` nhận thêm `env_*` ID; Workflow
được cấp capability `environment.*` thay vì `workspace.isolate`.

### 2. Khai báo môi trường: `.rushdino/environment.toml`

Một file cam kết trong repo, tách pha giống các sản phẩm trên. Định dạng TOML
cho khớp `config.toml` (đã chốt; không dùng `.claude/launch.json`). File có
`version` và được thiết kế để mở rộng: bảng chưa biết bị từ chối kèm lỗi rõ ở
version hiện tại, thêm khả năng mới bằng bảng mới và tăng `version`, không đổi
nghĩa khóa cũ. Các phần mở rộng dự kiến: `[[services]]` nhiều service,
`[data]` theo chiến lược, `[access]`, sau này `[container]`.

```toml
version = 1

[setup]                      # chặn, idempotent; có mạng HTTPS
run = ["bun install --frozen-lockfile", "bun run build"]
cache_key = ["bun.lock"]     # APFS clone node_modules/ build output theo hash
copy_from_source = [".env.local"]   # file bị ignore, copy từ checkout người dùng

[[services]]                 # detached, sống tới khi Environment dừng
name = "web"
run = "bun run dev --port $PORT"
port = "auto"                # server cấp; "fixed:3000" nếu OAuth bắt buộc
ready = { http = "/", timeout_s = 60 }
primary = true               # URL chính hiển thị cho người dùng

[access]
proxy = "auto"               # auto | shared | dedicated; xem mục 4

[data]
strategy = "sqlite-copy"     # none | sqlite-copy | postgres-template | supabase-branch | container
source = "data/dev.sqlite"
seed = "bun run db:seed"     # lệnh shell, chạy một lần sau setup

[teardown]
run = ["bun run db:drop-local"]
ttl_hours = 72
```

Trước `[setup] run`, server chuẩn bị worktree như `scripts/worktree/create.sh`:
copy các file vừa khớp `.worktreeinclude` ở gốc checkout người dùng vừa bị
gitignore (không lấy từ worktree anh em trong `.rushdino/worktrees/`), rồi chạy
`.rushdino/hooks/worktree-setup` đã commit trong worktree (nếu có) với
`RUSHDINO_WORKTREE` và `RUSHDINO_WORKTREE_SOURCE`, cùng fence, timeout và log
với setup. Đây là nơi khai báo file như `.env.local`; khóa `copy_from_source`
chưa làm.

Khi repo chưa có file này, PM/agent có thể **đề xuất** một bản
`environment.toml`, người dùng duyệt rồi mới commit — không tự suy đoán lệnh và
chạy ngầm.

### 3. Tiến trình: lớp "service" mới trong Supervisor

`exec.process` giữ nguyên ngữ nghĩa task ngắn. Thêm một loại launch riêng:

- Fence `Network::HttpsAndLoopback`, ghi chỉ trong worktree + cache được phép.
- **Không** kẹp theo deadline task hay giới hạn 30 phút của `exec.process`
  (đã chốt: service được chạy lâu); giới hạn bằng TTL/idle của Environment
  và kill switch toàn cục vẫn dừng được mọi service.
- Domain label riêng `env:<id>:<service>` để `stop`/teardown giết cả nhóm,
  dùng lại cơ chế SIGTERM → grace → kill theo label đã có.
- Supervisor không được thoát khi idle nếu còn service sống; khi server khởi
  động lại, reconcile: service không còn sống → trạng thái `stopped`, người dùng
  bấm "Start" lại (snapshot file, không snapshot tiến trình).
- Log stdout/stderr vào ring buffer + artifact để UI và validator đọc.

### 4. Truy cập: port + hostname ổn định

- Server cấp port trống trong một dải riêng (ví dụ 41000–41999), truyền qua
  `PORT` và biến `RUSHDINO_ENV_*`.
- Reverse proxy trong server định tuyến theo Host header
  `<env>.<project>.localhost` → `127.0.0.1:<port>`. `*.localhost` tự trỏ về
  loopback nên không cần DNS. URL bookmark được kể cả khi port đổi.
- **Chế độ proxy do agent quyết định** (đã chốt), ghi trong `[access].proxy`
  hoặc tham số khi tạo Environment:
  - `shared`: dùng chung listener web hiện có (`28848`), định tuyến theo Host.
    Ít port, đi chung đường `tailscale serve`.
  - `dedicated`: một listener proxy riêng cho prototype. Dùng khi app cần origin
    tách hẳn, đường dẫn gốc `/`, cookie riêng, hay đụng route của workspace.
  - `auto`: runtime chọn `shared`, chuyển `dedicated` khi listener web tắt
    (`web.enabled = false`) hoặc service khai báo yêu cầu origin riêng.
  Agent phải ghi lý do lựa chọn vào evidence; runtime vẫn cưỡng chế các luật
  bảo mật bên dưới bất kể chế độ.
- Phải hỗ trợ WebSocket upgrade (HMR) và không chuyển cookie/HMAC của operator
  sang service. Tách origin khỏi web workspace để prototype không đọc được
  phiên RushDino.
- Thử trên điện thoại: tùy chọn publish qua `tailscale serve` theo đường dẫn
  hoặc port riêng, mặc định tắt.

### 5. Dữ liệu

Mặc định an toàn: **không bao giờ trỏ prototype vào dữ liệu đang dùng thật**.

| Chiến lược | Khi nào | Cơ chế |
| --- | --- | --- |
| `none` | App tĩnh, CLI | — |
| `sqlite-copy` | App dùng SQLite | `VACUUM INTO` file DB (`source`, tương đối trong repo) vào cùng đường dẫn trong worktree; `RUSHDINO_ENV_DATABASE_PATH` |
| `postgres-template` | Postgres cục bộ | `createdb -T <source> rushdino_env_<id>` qua `DATABASE_ADMIN_URL`; URL vào `url_env` (mặc định `DATABASE_URL`) và `RUSHDINO_ENV_DATABASE_URL`; `dropdb` khi remove |
| `supabase-branch` / `neon-branch` | DB cloud | branch per Environment qua API; credentials riêng |
| `container` | Cần service khác (Redis, queue) | về sau: Docker/OrbStack/Apple `container` |

Seed là một lệnh shell chạy một lần sau setup, dưới cùng fence và log (theo Heroku `postdeploy`, Supabase `seed.sql`); `start` không chạy lại.

### 6. Secrets

- Setup được đọc secret cần cho install (registry token) từ `credentials.toml`
  hoặc Keychain; không ghi vào log/trace/evidence.
- `copy_from_source` chỉ copy file người dùng chỉ định từ checkout của họ.
- Pha agent không tự tải lại secret. Về sau có thể thêm proxy tiêm credential
  như Claude cloud/Copilot.

### 7. Vòng đời

```mermaid
stateDiagram-v2
    [*] --> provisioning: Workflow/PM yêu cầu
    provisioning --> ready: setup + data + services sẵn sàng
    provisioning --> failed: lỗi setup (giữ log)
    ready --> stopped: idle/TTL/người dùng dừng
    stopped --> ready: Start lại (dùng cache)
    ready --> handed_off: merge / PR / integrate
    ready --> discarded: người dùng bỏ
    stopped --> discarded: hết TTL
    handed_off --> [*]: dọn worktree + DB
    discarded --> [*]: dọn worktree + DB
```

- Một Task phase có thể có nhiều Environment (ví dụ hai phương án để so sánh).
- **Candidate đổi ⇒ evidence cũ mất hiệu lực**: Environment ghi `candidate_commit`;
  mỗi lần agent sửa, validator phải chạy lại trên commit mới (theo bảng
  Verify/Repair của factory).
- GC định kỳ dọn Environment `discarded/handed_off` và worktree mồ côi, chạy
  `git worktree prune`.

### 8. Bàn giao

Ba lựa chọn ở cuối, người dùng chọn trên UI:

1. **Tạo PR** từ branch của Environment (khớp factory, khuyến nghị cho repo có remote).
2. **Merge cục bộ** vào base branch (người dùng tự xử lý conflict).
3. **Giữ lại** để tiếp tục giao việc sửa trên cùng Environment.

Không dùng `workspace.integrate` cho trường hợp này: nó áp diff vào folder
không có commit, mất danh tính git.

Đã triển khai (đợt 4) qua `POST /api/environments/:id/handoff`, giữ khóa của
Environment nên bấm hai lần trả lại kết quả cũ:

- **PR**: kiểm tra `origin` và `gh auth status`; nếu `gh pr list --head <branch>`
  đã có PR thì lưu `pr_url` và trả về, nếu không thì push và
  `gh pr create --draft --base <base>`. Không có `gh` thì push và trả compare
  URL. Environment vẫn chạy để tiếp tục sửa. Node `draft_pr` của Delivery truyền
  `prUrl` vào `environment.release` để lưu lên Environment.
- **Merge**: base phải là branch cục bộ và đang được checkout, thư mục Project và
  worktree sạch; merge base vào worktree trước (conflict thì abort ở đó), rồi
  `merge --no-ff` branch vào thư mục Project. Hook git (post-merge…) chạy ngoài
  fence. Kết thúc ở `handed_off`.
- **Bỏ**: kết thúc ở `discarded`, giữ branch; chỉ khi branch đã merge vào base
  mới có tùy chọn xóa bằng `git branch -d`.
- Merge và bỏ dừng service, xóa DB và worktree, giữ dòng với `expires_at` = 30
  ngày để collector dọn. Node retry gặp Environment đã kết thúc thì tách node
  khỏi dòng cũ (`node_id = NULL`) và tạo Environment mới: quyết định của operator
  vẫn đứng. Kill switch không chặn bàn giao vì đây là thao tác của operator.
- `base_ref` lấy từ `base` khi tạo, nếu không thì branch đang checkout; HEAD tách
  rời để trống và UI hỏi base.

### 9. Hợp đồng với agent và validator

- Script nhận `RUSHDINO_ENV_ID`, `RUSHDINO_ENV_URL`, `RUSHDINO_ENV_WORKSPACE`.
  Đã làm: setup, service và phiên `coding_agent.run` có `environmentId` nhận các
  biến này.
- `coding_agent.run` chạy với `cwd` = worktree của Environment. Đã làm cho v4
  (`environmentId`, loại trừ với `workspaceId`); v3 truyền environment ID qua
  edge vào input của node `agent_session`.
- Validator được gọi HTTP tới URL của Environment, chạy smoke test, chụp ảnh
  bằng trình duyệt headless; ảnh/log thành artifact gắn `candidate_commit`.
  Đã làm phần gọi HTTP: lệnh và hàm `environment.probe` gọi service chính qua
  loopback của server (không mở loopback cho domain `exec`), trả status, body có
  giới hạn và `stale` khi HEAD khác `candidate_commit`. Chưa có ảnh và artifact.
- Một Workflow hoặc Task chỉ dùng được Environment mà nó tạo; node tạo lại
  (retry) dùng lại Environment của chính node đó.
- Workflow validator coi "Environment `ready` + smoke test đạt trên đúng
  candidate" là một tiêu chí bàn giao khi Task yêu cầu prototype.

### 10. UI

Task detail có thẻ **Prototype**: trạng thái, URL (mở trong trình duyệt/app),
commit đang chạy, log từng service, ảnh validator, nút Start/Stop/Restart,
"Mở trong terminal/IDE", và hành động bàn giao "Tạo PR / Merge / Bỏ". Khi triển
khai UI phải cập nhật [RushDino Mock](https://claude.ai/artifact/F5Nvbv3AnkCTgNvWC4iAB5). Đã triển khai ở đợt 4 (trừ ảnh validator và "Mở trong
terminal/IDE"); [RushDino Mock](https://claude.ai/artifact/F5Nvbv3AnkCTgNvWC4iAB5) có thẻ và hộp thoại bàn giao.

## Schema dự kiến (planned)

Một bảng `workflow_environments` (id, task_id, phase_id, project_id,
source_folder_id, base_commit, branch, candidate_commit, worktree_path,
spec_hash, state, data_strategy, data_ref, created_at, last_active_at,
expires_at) và `workflow_environment_services` (environment_id, name, port,
domain_label, state, log_artifact). Khi triển khai, tạo migration mới và cập
nhật [schema](../schema/environments.md).

## Lộ trình

| Đợt | Phạm vi | Xong khi |
| --- | --- | --- |
| 0 — Spike | Worktree có branch + một service loopback + URL `*.localhost`, gọi tay qua CLI | Một repo web mẫu chạy được bằng URL; dừng/dọn sạch process và worktree |
| 1 — Runtime | Bảng Environment, service launch trong Supervisor, cấp port, proxy, reconcile khi restart, GC | Restart server không để lại process mồ côi; hai Environment song song không đụng port |
| 2 — Workflow (đã xong 2026-10-18) | Capability `environment.*`, `coding_agent.run` nhận env ID, biến `RUSHDINO_ENV_*`, validator gọi URL | Template Delivery của factory tạo Environment thay vì tự tạo worktree bằng instructions |
| 3 — Dữ liệu (đã xong 2026-10-18) | `sqlite-copy`, `postgres-template`, seed | Prototype không đọc/ghi DB thật; teardown xóa DB |
| 4 — UI (đã xong 2026-10-18) | Thẻ Prototype, bàn giao PR/merge/bỏ | Người dùng thử, chọn bàn giao mà không mở terminal |
| 5 — Mở rộng | Container/Apple `container`, branch Supabase/Neon, tailscale publish, cache setup | Theo nhu cầu |

## Quyết định đã chốt (2026-10-18)

1. Service của Environment được chạy dài hạn, ngoài giới hạn 30 phút của
   `exec.process`; dừng bằng TTL/idle, người dùng hoặc kill switch.
2. Worktree đặt trong working folder của Project:
   `<project-folder>/.rushdino/worktrees/<env-id>`, nới `writable_folder` bằng
   allowlist theo Environment.
3. Khai báo bằng `.rushdino/environment.toml` có `version`, mở rộng bằng bảng mới.
4. Proxy `shared` hay `dedicated` do agent quyết định (mặc định `auto`).

Còn mở: container (Docker/OrbStack/Apple `container`) để đợt 5 trừ khi có
Project cần ngay.
