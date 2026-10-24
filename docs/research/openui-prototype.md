# OpenUI prototype: web và WKWebView

Ngày kiểm chứng: 2026-10-16. Prototype độc lập, chưa nối vào chat/agent/SQLite.

## Chạy thử

Từ repository root, cần Bun, Xcode command-line tools và macOS 26:

```sh
./scripts/openui-prototype.sh web
# http://127.0.0.1:4174

./scripts/openui-prototype.sh macos
```

Hai lệnh build cùng entry React/OpenUI thành `web/dist-openui`; native chép nguyên
bundle vào `dist/RushDinoOpenUI.app/Contents/Resources/OpenUI`. Build production
web không xóa thư mục prototype. Native dùng app bundle riêng, không khởi động
server hoặc đọc runtime home/credentials. Bundle HTML/JS/CSS chạy offline trong
WKWebView qua `loadFileURL`; chưa đưa vào SwiftPM/Xcode release của app chính.

Kiểm chứng có thể chạy lại:

```sh
# Giữ server prototype đang chạy; cần Python Playwright và Chrome đã cài.
python3 web/scripts/openui-smoke.py --out /tmp/rushdino-openui-web
./scripts/openui-prototype.sh smoke /tmp/rushdino-openui-native
```

Smoke native chờ kết quả và trả exit code khác 0 khi fail/timeout. JSON, process
snapshots và ảnh nằm trong thư mục truyền vào. Native chỉ chụp ảnh khi cửa sổ
visible; snapshot không chờ một repaint bị WebKit trì hoãn khi cửa sổ bị che.
Web có nút Export metrics để lưu số đo của phiên tương tác thủ công.

## Phạm vi và contract đã có

- Pin `@openuidev/react-lang` và `@openuidev/lang-core` ở 1.0.1, Zod ở 4.6.7.
  Registry chung gồm summary, bảng filter, chart có nhãn, checklist và host action.
- Chỉ host chọn một trong bốn fixture đã đóng gói: dashboard, bảng 200 dòng,
  source không hợp lệ, source quá 64 KiB. Không có đầu vào source tùy ý từ model.
- Parse gate chạy trong Blob Worker, có timeout 2 giây; kiểm tra root, lỗi schema,
  incomplete/unresolved references và từ chối Query/Mutation. Renderer parse lại
  fixture đã admit. Đây chưa phải validator cho source đối kháng.
- Browser dùng iframe `sandbox="allow-scripts"`, opaque origin; parent kiểm tra
  window gửi, protocol/panel/generation ID, thứ tự event và kích thước. WKWebView
  dùng data store không persistent, kiểm tra main frame, file URL và cùng envelope.
  Navigation/popup ra ngoài bundle bị chặn; CSP không cho network, script/CDN hay form submit.
- Local state thuộc host, key `panelId/fixture`. Filter/checklist giữ qua remount,
  tách giữa hai panel, reset khi browser reload hoặc native host mới. Fixture
  bất biến trong một bundle nên spike chưa cần `sourceHash` của production contract.
- Action `openEntity(sample-project)` chỉ xác nhận host đã nhận; không điều hướng
  thật, không tạo Run, không gọi LLM hay thay đổi Task. Không truyền HMAC vào renderer.
- Mỗi panel dùng shared ScrollArea; toolbar/footer nằm ngoài vùng cuộn. Có chọn
  0/1/2 panel, đổi theme, remount và text fallback. Mock đã được cập nhật trong
  [RushDino Mock](https://claude.ai/artifact/F5Nvbv3AnkCTgNvWC4iAB5).

Implementation: [shared renderer](../../web/src/features/intelligent-ui/prototype/panel.tsx),
[registry](../../web/src/features/intelligent-ui/prototype/library.tsx),
[web host](../../web/src/features/intelligent-ui/prototype/host.ts),
[native host](../../macos/prototypes/OpenUIPrototype.swift),
[build/run](../../scripts/openui-prototype.sh).

## Kết quả kiểm chứng

Máy: Apple M1 Pro, 8 cores, RAM 16 GiB, macOS 26.5.2; Chrome 155.0.8059.84 và
WKWebView của hệ điều hành. Có các build/test khác chạy đồng thời, số đo có nhiễu.
Browser plugin/skill không có trong catalog phiên làm việc; kiểm thử web dùng
Python Playwright với Chrome. Viewport web: 1280×900 và 390×700.

| Hành vi | Web | WKWebView |
| --- | --- | --- |
| Summary, bảng, chart, checklist hiển thị | Pass | Pass |
| Filter + checkbox + allowlisted host action | Pass | Pass |
| Remount giữ state; panel thứ hai độc lập | Pass | Pass |
| 20 vòng tháo/mount | Pass | Pass |
| 200 dòng, cuộn tới control cuối | Pass | Pass |
| Source lỗi/quá kích thước → text fallback | Pass | Pass |
| Event generation cũ bị bỏ qua | Pass | Pass |
| Theme và reset state | Pass | Pass |
| 0 panel tháo mọi iframe/WebView | Pass | Pass |
| Keyboard select → Tab/Space checkbox → Tab/Return host action | Chưa audit toàn bộ traversal | Pass qua native UI; `tabFocusesLinks=true` |
| Console error hoặc request ngoài bundle | Không có trong web E2E | Không có network capability; chưa có native network trace đầy đủ |

Một lỗi readiness đã được xác định: WebKit có thể có DOM đầy đủ nhưng dừng
`requestAnimationFrame` khi cửa sổ bị che. Bridge hiện báo ready từ React layout
effect sau DOM commit; sample ghi cả `measurement="dom-commit"` và `visibility`.
Native smoke sau sửa đã có cả sample `hidden` lẫn `visible` và hoàn tất. **Đây là
thời gian parse + commit DOM, không phải phép đo pixel đã được paint.**

Một lượt đo gồm 26 dashboard samples và một sample bảng dài; percentile dùng
nearest rank, bảng dưới chỉ lấy dashboard. Host time gồm tạo iframe/WKWebView,
tải assets, parse và DOM commit; timer native bắt đầu trước khi tạo WKWebView.

| Số đo (ms) | Web | WKWebView |
| --- | ---: | ---: |
| Parse + DOM commit p50 | 30.4 | 27.0 |
| Parse + DOM commit p95 | 94.0 | 34.0 |
| Host → DOM ready p50 | 81.3 | 189.7 |
| Host → DOM ready p95 | 258.1 | 236.1 |
| Panel đầu của lượt đo | 258.1 | 872.8 |

Nguồn số đo: `/tmp/rushdino-openui-web-ready/{metrics,results}.json` và
`/tmp/rushdino-openui-native-release-check/results.json`. Bundle khoảng 588 KB
không nén, gồm React/runtime, parser worker được nhúng và assets; không phải
phần tăng thêm của production web bundle, vì route sản phẩm chưa import nó.

RSS native host: 80.4 MiB trước panel, 110.3 MiB với một panel, 90.8 MiB sau 20
vòng remount, 91.7 MiB với hai panel và 76.3 MiB sau teardown. Tổng RSS các WebKit
PID mới xuất hiện so với baseline lần lượt khoảng 112.5/108.2/173.0/24.8 MiB.
Các process WebKit được OS reparent về PID 1; đây là delta PID quan sát được,
**không phải attribution/private footprint chính xác**. GPU process còn sống sau
teardown, nên không diễn giải là toàn bộ WebKit đã được giải phóng.

Web lưu RSS theo PID của phiên Chrome do CDP trả về, ở 0/1/2 panel và sau 20
remount. Tổng browser RSS bao gồm engine, GPU và các process khác; baseline đã
qua mount đầu. Không dùng tổng này để kết luận SwiftUI hay WKWebView nhẹ hơn.

`scripts/benchmark.py` đã chạy trước/sau với cùng release binary và mock LLM,
disposable home. Prototype không import vào server/production app; phép đo này
không phải benchmark tác động của một tích hợp production. Git HEAD và tải nền
thay đổi trong phiên làm việc nên không quy thay đổi latency server cho OpenUI.

## Các gate còn lại

- Tiếp tục phương án shared OpenUI cho MVP; prototype đã chứng minh cùng assets
  chạy được trong iframe và WKWebView. Chưa có bằng chứng cần đầu tư renderer
  SwiftUI riêng ở bước này.
- Chưa chốt release budget: một lần khởi tạo WebKit sớm hơn trong phiên mất
  khoảng 2.2 giây, trong khi lượt đo ở bảng là 0.87 giây. Cần nhiều cold launches,
  paint timings và private footprint trên máy nhàn rỗi trước khi chốt p95 cold ≤1 s.
- Chưa kiểm chứng VoiceOver, physical clipboard/toàn bộ focus traversal, transcript 50
  messages/scroll anchoring, web-process crash recovery hoặc nguồn đối kháng.
- Chưa có `PanelDocument`, capability projection, verified snapshot bindings,
  server scope checks, input-broker integration, generated-model corpus hay
  streaming. Không bật fixture gate cho source model bằng cách bỏ kiểm tra ID.

Repo checks: web build/typecheck/lint và 8 gateway tests pass; 78 Swift tests pass;
workspace check, Clippy và toàn bộ workspace tests pass khi dùng `RUSTC_WRAPPER=`
vì sccache lỗi quyền. Lượt test đầu có một timeout ở
`task_processes::failed_phases_plan_repairs_without_replaying_attempts_or_accepting_failed_proof`;
test này pass riêng (24.51 giây), sau đó toàn bộ suite pass khi chạy lại.
Smoke app chính build được nhưng fail ở
`experiments: dropping a skill did not shrink the skill index`.
Lỗi Experiments không đi qua prototype. Không coi smoke app chính đã xanh.
