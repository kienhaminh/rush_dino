# Kế hoạch tích hợp OpenUI vào RushDino

Ngày cập nhật: 2026-10-16. Prototype độc lập đã dẫn tới tích hợp trong chat;
contract thực thi nằm tại [OpenUI contract](../implementation/openui-contract.md)
và [ADR 0034](../adr/0034-shared-openui-panels.md). Phần kế hoạch dưới đây giữ bối
cảnh khảo sát; các đề xuất về state chỉ trong bộ nhớ đã được thay bằng state
bền vững, có kiểm tra phiên bản. Xem [kết quả prototype](openui-prototype.md).
Luồng tích hợp và cách chạy kiểm thử: [OpenUI verification](../implementation/openui-verification.md).
Phạm vi đã xác nhận: **web và macOS cùng có intelligent UI trong bản đầu tiên**.
Tài liệu này dựa trên working tree hiện tại, gồm các thay đổi đang phát triển.
Chi tiết upstream và nguồn: [khảo sát OpenUI](openui-library-findings.md).

## Đề xuất

**Chọn React/OpenUI dùng chung cho web và WKWebView trên macOS ở bản đầu.**
SwiftUI tiếp tục quản lý transcript, cửa sổ, composer và form hiện có. Rust sở hữu
run, dữ liệu gốc, policy và input broker. Runtime UI quản lý state cục bộ và phát
event có kiểu; renderer chịu trách nhiệm vẽ component. Host chuyển event tới
navigation hoặc dịch vụ nghiệp vụ đúng scope.

Tách contract giữa các lớp ngay từ đầu, nhưng dùng runtime/renderer có sẵn của
OpenUI trong cùng vùng hiển thị được cô lập. Không xây compiler DIL, giao thức
binary UI operations hay renderer SwiftUI đầy đủ trong MVP. Renderer SwiftUI
riêng là lựa chọn đầu tư tiếp theo cho một catalog giới hạn nếu prototype chứng
minh WKWebView không đạt yêu cầu hoặc sản phẩm cần trải nghiệm native sâu hơn.

MVP hiển thị payload hoàn chỉnh sau khi run kết thúc, trên cả hai nền tảng.
Streaming là một phần mở rộng riêng, vì hiện web dùng polling và tool `message`
chỉ gắn presentation vào câu trả lời cuối. Không cần đổi provider, đưa LangGraph
vào Rust, hoặc thay toàn bộ chat để có bản đầu tiên.

Đây là khuyến nghị kỹ thuật, chưa phải khả năng đã kiểm chứng trong app. Quyết
định phát hành phụ thuộc prototype trên cả hai nền tảng. Có thể dừng lựa chọn
WKWebView nếu không đạt gate bên dưới; không thay yêu cầu hai nền tảng bằng bản
web-only hoặc native chỉ hiện fallback.

## Bằng chứng mới và giới hạn áp dụng

OpenAI công bố thư viện component streamable, compiler và model được huấn luyện
để chọn cách trình bày. [Công bố chính thức](https://openai.com/index/gpt-6-for-everyone/)

Phân tích của Thesys mô tả DIL → server compile → JS/JSON → runtime sandbox →
operations → component của host. Bài ghi nhận local interaction, binding dữ liệu
theo reference và AppBlock cho HTML/JS riêng. Đây là reverse engineering trên
web, không phải đặc tả OpenAI hay bằng chứng về SwiftUI/macOS; nhóm chưa khảo sát
mobile. [Bài gốc](https://x.com/rabi_guha/status/2108238432355123572),
[phương pháp và phân tích](https://www.openui.com/blog/how-chatgpt-intelligent-ui-works)

OpenUI có parser/runtime riêng cùng Query/Mutation qua `toolProvider`; không mặc
định có compiler DIL hoặc giao thức operations của ChatGPT. Học cách phân chia
trách nhiệm, không phụ thuộc implementation nội bộ của ChatGPT.
[Kiến trúc OpenUI](https://www.openui.com/docs/openui-lang/architecture)

## So sánh WKWebView và renderer SwiftUI riêng

Các nhận định về chi phí và hiệu năng dưới đây là đánh giá cho RushDino, cần đo
bằng prototype; không phải benchmark của OpenUI hoặc Apple.

| Tiêu chí | A — React/OpenUI trong WKWebView | B — Renderer SwiftUI riêng |
| --- | --- | --- |
| UI thực sự được vẽ bằng gì? | HTML/CSS trong một vùng của app SwiftUI | SwiftUI/AppKit/Charts cho từng node trong catalog được hỗ trợ |
| Tái sử dụng với web | Cùng parser, component React, logic và fixtures | Chung contract/data/events; cần implementation view thứ hai |
| Ngôn ngữ đầu vào | Dùng trực tiếp OpenUI Lang với registry đã pin | Cần adapter từ OpenUI sang cây semantic có kiểu, hoặc một schema mới; React component không tự chuyển sang SwiftUI |
| State và biểu thức | Tái sử dụng runtime OpenUI, giới hạn capability | Phải thống nhất binding, identity, events và expression semantics; không chỉ viết View |
| Tích hợp macOS | Cần bridge cho focus, height, navigation và clipboard | Thuận lợi hơn cho control, selection, keyboard và accessibility native; vẫn phải kiểm thử |
| Accessibility | DOM có ngữ nghĩa và VoiceOver qua WebKit; thử kỹ khi nằm trong transcript | Có thể dùng semantics native; không tự bảo đảm chart/table đã accessible |
| Memory/khởi tạo | Thêm web content process, JS và DOM; tránh một WebView cho mọi message lịch sử | Có thể giảm DOM/WebView nếu bỏ được JS host; runtime JS riêng vẫn có chi phí |
| Theme/layout | Cùng semantic tokens với web; xử lý font/scale riêng cho host | Cần ánh xạ tokens và quy tắc layout, kiểm tra khác biệt hai renderer |
| Lỗi và cô lập | WebKit lifecycle, web process crash, parser hang, bridge timeout | Lỗi adapter/view/state; nếu chạy JS thì vẫn phải có runtime cô lập và watchdog |
| Cập nhật OpenUI | Pin và nâng một shared bundle | Adapter cùng hai renderer phải vượt compatibility fixtures |
| Phạm vi hỗ trợ | Nhanh đạt cùng catalog trên hai nền tảng | Nên bắt đầu subset rõ ràng; node không hỗ trợ phải fallback hoặc chọn host khác cho cả panel |
| Độ phức tạp ban đầu | Thấp hơn, phù hợp MVP đồng thời web/macOS | Cao hơn do thêm semantic contract và implementation thứ hai |

**Lý do chọn A:** RushDino đã có web React/shadcn, trong khi đường Swift hiện chỉ
giữ Markdown. A tập trung công sức vào dữ liệu đúng, state, action và persistence
cho cả hai client. B có lợi khi native interaction trở thành yêu cầu sản phẩm
đo được, nhưng hiện chưa có renderer SwiftUI upstream để tích hợp trực tiếp.

**Gate chuyển sang B:** prototype A vẫn không giải quyết được keyboard/VoiceOver,
scroll/focus hoặc vượt ngân sách memory/latency đã chốt; hoặc nhóm sản phẩm yêu
cầu control native mà bridge không đáp ứng. Khi đó làm adapter subset và nghiệm
thu hai nền tảng lại, cập nhật ước lượng trước implementation. Nếu A đạt gate,
không xây B chỉ để mô phỏng kiến trúc ChatGPT.

### Nếu chọn SwiftUI riêng, cần xây gì?

Phương án B để khảo sát: OpenUI source → parser/evaluator đã pin trong JS host
được cô lập → adapter → `NativePanelTree` → renderer SwiftUI. Tree có node ID ổn
định, kind, typed props, children và event IDs; Swift gửi value/event trở lại
runtime, không nhận function hoặc source JavaScript để chạy trong View.

`NativePanelTree` là contract mới của RushDino, chưa tồn tại trong upstream.
Prototype phải chứng minh lấy được dữ liệu cần thiết qua API công khai; nếu chỉ
làm được bằng React internals, không chấp nhận đường này. Không giả định OpenUI
đã hỗ trợ remote rendering. Chọn snapshot tree trước; chỉ thêm patch operations
khi số đo chứng minh cần. Renderer không đọc trực tiếp AST upstream không version.

Ban đầu có thể dùng hidden WKWebView làm JS host dù component hiển thị bằng
SwiftUI. Đây vẫn có chi phí WebKit. Chuyển sang JavaScriptCore/helper process là
dự án runtime riêng: JSC trong tiến trình app không tự tạo ranh giới bảo mật hay
khả năng chấm dứt CPU hang an toàn. Chưa chọn engine này trong MVP.

Subset đầu tiên của B: text, stack, card, metric, table đơn giản, checklist và
navigation; chart/layout mở rộng chỉ thêm khi có parity tests. Đánh giá capability
trước mount; có thể dùng WKWebView cho toàn panel không hỗ trợ, không trộn hai
runtime quản lý cùng một form. Nếu bỏ hoàn toàn WebView, phải thu hẹp catalog
chung hoặc hiển thị fallback, không thể tuyên bố hỗ trợ toàn OpenUI Lang.

## Trải nghiệm cần đạt

| Tình huống | UI phù hợp | Hành vi ban đầu |
| --- | --- | --- |
| Tổng hợp kết quả nghiên cứu | Thẻ kết luận, bảng so sánh, danh sách nguồn | Sắp xếp/lọc cục bộ, mở nguồn |
| Báo cáo Task/Workflow | Tóm tắt trạng thái, checklist tiêu chí, liên kết kết quả | Mở màn hình chi tiết theo ID đã xác minh |
| Báo cáo usage hoặc hiệu năng | Số liệu, biểu đồ nhỏ, bảng dữ liệu đi kèm | Xem snapshot và thời điểm lấy dữ liệu |
| Agent cần thông tin bổ sung | Form có điều kiện hiện có | Trả lời đúng input request đang chờ |

Agent quyết định khi nào bảng, biểu đồ hoặc thẻ giúp người dùng hiểu hơn; câu trả
lời ngắn vẫn dùng văn bản. V1 giới hạn một panel OpenUI trong mỗi câu trả lời,
cho phép nhiều component bên trong panel. Kết quả luôn có bản văn bản đủ nghĩa
để copy, tìm kiếm, đọc bằng client cũ hoặc gửi qua Telegram.

Không đưa thao tác xóa, chạy shell, phê duyệt Spec hay khởi chạy Workflow trực
tiếp vào component của MVP. Khi bổ sung sau này, chúng đi qua dịch vụ nghiệp vụ
và các quy tắc hiện có; một button do model tạo không tự mang quyền thực thi.

## Điểm tích hợp đã xác minh trong repository

| Khu vực | Hiện trạng | Công việc cần làm |
| --- | --- | --- |
| [`RichContent`](../../crates/common/src/rich_content.rs) | `fallbackText` và enum block: text, code, links, image, buttons | Thêm block `openui` có version, giới hạn kích thước và fallback |
| [`PresentMessageTool`](../../crates/agent/src/tools/present_message.rs) | Tool tên `message`, nhận payload cho câu trả lời cuối | Mở rộng schema và chỉ dẫn generation; giữ semantics của tool |
| [`tool_dispatch`](../../crates/agent/src/tool_dispatch.rs), [`conclude`](../../crates/agent/src/react_loop/model_turn.rs) | Payload `message` thành công cuối cùng được chọn; `content` lấy từ fallback | Giữ một presentation cuối; không ngầm cộng dồn nhiều tool call |
| [`conversation_storage`](../../crates/agent/src/conversation_storage.rs) | SQLite mã hóa rich content dạng `json`, `blocks`, `plain_text`, `markdown` | Kiểm tra round-trip block mới, dữ liệu cũ và rollback binary |
| [Conversation HTTP](../../crates/server/src/routes/conversations.rs), [WebSocket](../../crates/server/src/ws.rs) | Trả `rich_content` trong message/history và frame hoàn tất | Cùng contract và projection cho client không hỗ trợ |
| [Web message](../../web/src/features/chat/api.ts), [TurnView](../../web/src/features/chat/TurnView.tsx) | Web còn giữ blocks, render bằng nhánh theo `type` | Thêm renderer boundary và fallback rõ ràng |
| [Web useChat](../../web/src/features/chat/useChat.ts) | Poll mỗi 1 giây khi có run; 3 giây khi không có | MVP giữ cơ chế này; không hứa có UI token streaming |
| [Swift Models](../../macos/Sources/RushDinoCore/Models.swift), [ChatSocket](../../macos/Sources/RushDinoCore/ChatSocket.swift) | Cả HTTP decode và WS completion đều chuyển rich content thành Markdown | Giữ typed payload đến view, không làm mất structure |
| [Swift RichContent](../../macos/Sources/RushDinoCore/RichContent.swift), [ChatTranscript](../../macos/Sources/RushDinoCore/ChatTranscript.swift), [ChatTurns](../../macos/Sources/RushDinoMac/Views/ChatTurns.swift) | Unknown block bị bỏ qua; lượt trả lời hiển thị Markdown | Bảo toàn rich payload trong grouping, equality/copy và render panel |
| [Agent forms](../agent-forms.md) | Schema và câu trả lời do server xác thực; web/native dùng chung input broker | Tái sử dụng vòng đời này, không tạo một form engine cạnh tranh |

`CONTEXT.md` được AGENTS.md nhắc đến nhưng không có trong checkout khi khảo sát.
Đối chiếu kiến trúc bằng [ARCHITECTURE.md](../../ARCHITECTURE.md),
[ADR 0013](../adr/0013-ui-actions-run-in-background-sessions.md),
[ADR 0016](../adr/0016-agents-decide-when-to-ask.md) và mã nguồn thực tế.

## Thiết kế chung cho hai client

```mermaid
flowchart TD
    R[Registry và schema có version] --> P[Prompt sinh lúc build]
    P --> A[Agent tạo OpenUI source và data references]
    A --> V[Rust admit envelope và scope]
    S[Tool results và snapshot đã xác minh] --> V
    V --> D[PanelDocument bền vững trong SQLite]
    D --> H[HTTP history và WS completion]
    H --> U[Shared OpenUI runtime: parse, local state, events]
    U --> W[Shared React renderer: web sandbox hoặc macOS WKWebView]
    W --> B[Host adapter: web shell hoặc Swift]
    B --> I[Navigation, API, input broker]
    W --> F[Fallback khi lỗi hoặc thiếu capability]
    U -. Adapter subset, sau MVP .-> N[NativePanelTree]
    N -. Tùy chọn .-> K[Renderer SwiftUI]
```

Sơ đồ thể hiện ownership; mỗi panel/client có runtime riêng, không có một
runtime global dùng chung state của mọi người dùng. Trong A, OpenUI runtime và
React renderer vẫn có thể chạy cùng JS context. Việc tách module/contracts không
đồng nghĩa đã chuyển evaluator sang worker như ChatGPT. Transport, dữ liệu và
action của RushDino không được phụ thuộc React hooks hoặc DOM.

### Component registry và prompt

- Dùng `@openuidev/react-lang` và component riêng của RushDino. Chỉ thêm package
  UI có sẵn nếu prototype chứng minh cần; không mặc định kéo toàn bộ chat SDK.
- Khởi đầu với khoảng 8–10 component: stack, text, card, metric, table, bar chart,
  checklist, sources, navigation link và input-request reference. Props có schema;
  không nhận arbitrary HTML, JavaScript, CSS hoặc URL API.
- Tái dùng shadcn/Base UI và semantic tokens đang có. Tách logic/component dùng
  chung vào `web/src/features/intelligent-ui/`; hai entry point dùng cùng nguồn:
  web app và native renderer bundle. Chưa cần tạo thêm monorepo package.
- Sinh prompt/schema từ registry lúc build bằng Bun; đưa artifact version/hash
  vào Rust cùng release. Không cần chạy Node để dựng prompt mỗi turn. Có kiểm tra
  phát hiện prompt và renderer khác version. Prompt ổn định trong một epoch;
  chỉ nạp khi capability trình bày được bật để tránh tăng mọi request vô ích.
- Pin phiên bản thực tế đã kiểm chứng bằng `bun.lock`; version trong GitHub main
  không được coi tự động là phiên bản đã publish và tương thích.
- V1 dùng subset khai báo tĩnh, references và component do RushDino viết. Sorting,
  filtering và checklist do component xử lý qua local state có kiểu. Chưa cho
  model khai báo Query/Mutation hoặc logic JavaScript tùy ý. Chức năng tương tác
  vẫn có ở MVP; mở rộng expression/reactive capabilities theo từng gate sau đó.

### Envelope và persistence

Giữ block `openui` trong `RichContent`; tên này xác định format source, không
ép cách render. Nội dung được mô hình hóa thành `PanelDocument` có version gồm
`libraryId`, `libraryVersion`, `source`, `sourceHash`, `dataBindings`, `snapshotAt`
và `fallbackText`. `panelId`, hash và binding đã resolve do server tạo; model chỉ
đề xuất source và references. Không lưu tên engine WKWebView/SwiftUI trong message.
Đây là **contract mới của RushDino**, không phải wire format có sẵn của OpenUI.
`RichContent.fallbackText` tiếp tục chứa toàn bộ câu trả lời bằng văn bản. Run,
conversation, project và message identity lấy từ server context.

V1 lưu source hoàn chỉnh, registry version, snapshot và fallback bất biến. Không
lưu compiled JavaScript hay native tree làm nguồn dữ liệu chuẩn. Chúng là output
có thể dựng lại của phiên bản adapter tương ứng, nếu sau này có adapter.

**Binding dữ liệu:** custom components như Metric/Table nhận `dataRef` thay vì
cho model chép lại các con số hệ thống. Server chỉ resolve reference từ tool
result/snapshot đã admit của run đúng scope; field và shape phải nằm trong schema.
Renderer đọc binding từ context RushDino cung cấp, không mở URL do model chọn.
Reference thiếu/sai scope bị từ chối hoặc hiện lỗi, không thay bằng giá trị model
tự đoán. Source vẫn có thể chứa lời giải thích; binding không bảo đảm mọi lời
diễn giải của model đúng. Bảng dữ liệu demo phải được gắn nhãn rõ ràng.

Mở lại lịch sử hiển thị snapshot tại thời điểm trả lời, không tự chạy query.
Fallback cho các giá trị chính được host/server tạo từ cùng snapshot; không
dựa riêng vào việc strip OpenUI source vốn có thể làm mất giá trị tính toán.
Client không hỗ trợ vẫn thấy được kết luận và số liệu chính.

Envelope có thể dùng storage hiện tại mà không thêm bảng, nhưng phải kiểm tra
encoding trước khi chốt. Chỉ thêm migration mới nếu thực sự cần state bền vững
khác; khi đó cập nhật `docs/schema.md`, không sửa migration đã có.

### UI state và quyền sở hữu

| Dữ liệu | Owner | Vòng đời MVP |
| --- | --- | --- |
| Source, snapshot, fallback | Rust/SQLite | Bền vững và bất biến theo message |
| Filter, sort, tab, checklist của panel | Host store + runtime UI | Theo client và key `messageId/panelId/sourceHash`; giữ khi remount, reset khi reload/app restart |
| Câu trả lời form đang chờ | Input broker + renderer form hiện có | Giữ contract pending/submit/cancel hiện tại |
| Trạng thái Task/Workflow thực | Service nghiệp vụ | UI không thay đổi chỉ bằng local state |

Phân biệt checklist để khám phá kế hoạch với trạng thái task đã hoàn tất. Không
tự lưu toàn bộ opaque renderer state vào message. Nếu cần giữ local state sau
restart hoặc đồng bộ web/macOS, thêm API/store versioned riêng, optimistic
concurrency và migration sau MVP. V1 không hứa đồng bộ filter/tab giữa hai client.
Remount, renderer crash và đổi library version phải có quy tắc reset state rõ.

### Khả năng tương thích

- Client báo supported presentation/library version trong HTTP/WS. Khi thiếu
  capability, server chiếu panel về formatted text; không bỏ panel âm thầm.
- Web hiện trả `null` với block lạ; native chỉ dùng fallback khi không còn block
  chuyển được sang Markdown. Mixed content vì thế có thể mất thông tin. Cần test
  explicit cho cả mixed blocks và client cũ.
- Binary Rust cũ có enum đóng và có thể không đọc được row chứa block mới.
  Feature flag chỉ dừng generation, không giải quyết rollback storage. Trước khi
  bật ghi production, phải có compatibility release đọc được unknown blocks hoặc
  công cụ downgrade payload có backup và kiểm chứng; không hứa rollback chỉ bằng
  việc thay binary cũ.

### Hai host, cùng renderer và bridge hẹp

Build một bundle HTML/JS/CSS cục bộ từ cùng React entry/module với web, đóng gói
qua cả SwiftPM/dev app và Xcode release. App đã có WKWebView cho dictation, nhưng
đó không phải implementation renderer dùng lại trực tiếp.

Host Swift truyền payload/theme vào renderer qua serialization có cấu trúc,
không nối source của model vào chuỗi JavaScript thực thi. Bridge dùng contract
`PanelHostEvent` có protocolVersion, panelId, generationId, eventId và typed body.
Các event cho phép gồm `ready`, `heightChanged`, `stateChanged`, `openEntity`,
`openExternalSource` và `openInputRequest`. V1 mở form hiện có, không gửi form
values từ model-generated panel. Host kiểm tra panel/message identity,
frame/origin và trạng thái trước khi xử lý; kết quả có eventId để chống gửi lặp.

Web dùng sandboxed iframe cho panel, parent React shell giữ transport có quyền.
Parent kiểm tra `event.source`, session nonce và schema; iframe opaque-origin có
thể gửi origin `null`, nên origin không đủ làm kiểm tra duy nhất. Không đưa cookie,
HMAC hoặc generic fetch bridge vào iframe. Policy asset/CSP và khả năng bundle
offline phải được chứng minh ở giai đoạn 0. Hai host dùng cùng fixture bridge.

WKWebView không giữ HMAC secret, không truy cập tùy ý runtime API, không mở
navigation/popup hoặc tải script/font từ CDN. Host dùng `APIClient` hiện có cho
request có xác thực. Asset loading, CSP và custom scheme phải được thử trong
prototype; các API nền là [WKWebView](https://developer.apple.com/documentation/webkit/wkwebview),
[WKScriptMessageHandler](https://developer.apple.com/documentation/webkit/wkscriptmessagehandler)
và [WKURLSchemeHandler](https://developer.apple.com/documentation/webkit/wkurlschemehandler).

Panel ngắn nằm trong transcript; panel dài có thể mở rộng ra sheet. MVP giới hạn
tối đa hai panel mounted trên một surface, tính cả một panel expanded; dùng bản tóm
tắt có nút mở cho phần còn lại. Khi recycle, host giữ local state theo key trên;
chặn vòng lặp đo chiều cao và không làm mất anchor khi panel thay kích thước.
Phải thử chọn/copy text, Tab, VoiceOver, resize, dark mode và scroll anchoring.
Không duyệt MVP nếu chỉ web hoạt động hoặc native luôn hiện fallback.

### Validation và tương tác

Rust xác thực envelope/version/kích thước và các binding nghiệp vụ. Parser và
validator OpenUI chạy trong renderer chung; phải kiểm tra AST/props trước khi
mount và fallback khi lỗi. Chưa có bằng chứng về parser Rust tương đương, nên
không tuyên bố backend xác thực đầy đủ ngữ nghĩa OpenUI Lang trong phương án này.
Không dùng regex để giả làm parser. Nếu sau này cần server semantic validation,
đánh giá riêng JS validator/service và chi phí vận hành trước khi bổ sung.

Hạn mức khởi điểm để benchmark: 64 KiB source/panel, 256 KiB toàn PanelDocument
gồm bindings, 100 component nodes, depth 12,
200 rows và 500 chart points; một panel/message. Đây là ngưỡng đề xuất, cần đo,
không phải giới hạn upstream. Có parse gate trong worker với timeout, AST allowlist
và kiểm tra subset trước mount; spike phải chứng minh API upstream đáp ứng được.
Renderer có thể parse lại, nên phải kiểm chứng cả runtime render trên input được
admit. Giới hạn node không thay thế giới hạn expression/runtime. Không đăng ký
component fetch, iframe hoặc thực thi code từ source model.

Sandbox iframe không mặc nhiên tạo process riêng hay chống CPU hang. Timeout ở
cùng event loop cũng không đủ. Giai đoạn 0 phải chứng minh malformed/oversized
source không treo host, teardown được panel và trở lại fallback. Nếu chưa chứng
minh được, giảm subset hoặc thay isolation trước khi bật tính năng; không ghi
“an toàn” chỉ vì đã dùng ErrorBoundary/WKWebView.

Navigation chỉ tới entity được host/server xác minh thuộc scope. Form dùng
`requestId` đang pending và schema server đã admit; một reference trong UI không
được tạo request hay thay đổi schema. V1 có thể mở form hiện có từ panel; việc
đổi layout field qua OpenUI chỉ làm sau khi bảo toàn được toàn bộ contract form.
Submit đi qua `/api/input-requests/:id`; câu trả lời không phải permission grant.
Khi web và native cùng mở, server quyết định request đã resolved, client còn lại
refresh trạng thái; lỗi transport giữ câu trả lời để thử lại.

Form đang chờ vẫn xuất hiện qua `pendingInputRequests`/event `input_request`,
độc lập với panel của câu trả lời cuối. Không đợi `conclude` để hiển thị form,
vì run chưa thể hoàn tất khi còn chờ câu trả lời. MVP giữ renderer form hiện tại
trên cả hai client; reference từ panel chỉ có tác dụng nếu request vẫn hợp lệ.
Nếu cần OpenUI bố trí chính form đang chờ, đó là thay đổi riêng của input-request
presentation, phải đi cùng schema đã admit và không phụ thuộc final-message tool.

Các UI action tạo công việc sau MVP tiếp tục dùng service và background session
theo ADR 0013. Không tự đưa `onAction` thành một user message hoặc lệnh thực thi.
Không dùng Gateway/Autofix/cloud telemetry mặc định; mọi retry generation phải
có giới hạn, được tính usage và tôn trọng cancellation/spend hiện tại.

Không đưa AppBlock/HTML tùy ý vào catalog MVP. Mini app sinh code là capability
khác, cần sandbox, quyền network/storage, resource budget và test riêng. Tái sử
dụng host bridge không có nghĩa mini app được gọi mọi action của panel.

## Kế hoạch triển khai và điều kiện hoàn tất

Ước lượng sửa đổi **16–24 ngày công** cho A trên hai nền tảng, chưa gồm streaming;
đây là ước lượng lập kế hoạch, cần hiệu chỉnh sau prototype và không phải cam kết
lịch. Các phần dùng chung làm trước, phần host web/native có thể triển khai song
song nhưng được nghiệm thu cùng nhau. Phần tăng so với 12–18 ngày công trước là
data bindings, state/bridge contracts, isolation gate và so sánh native thực tế.
Nếu làm B sau A, dự trù thêm **12–20 ngày công cho subset nêu trên**, gồm adapter,
renderer và parity/recovery tests. Không dùng con số này để cam kết full OpenUI
Lang parity; phạm vi đó cần nghiên cứu riêng. Ngày công không phải số ngày lịch.

| Giai đoạn | Việc chính | Điều kiện hoàn tất |
| --- | --- | --- |
| 0 — So sánh prototype, 3–4 ngày | Cùng fixture card/table/filter trên web và WKWebView; một SwiftUI view với tree fixture để so interaction, chưa giả lập là full adapter | Ghi memory/latency/focus/VoiceOver và isolation; chốt A hoặc mở spike B; chốt budget và subset trước implementation |
| 1 — Contract và lưu trữ, 3–4 ngày | `PanelDocument`, data binding từ snapshot, state key/event schema, capability projection, fallback, rollback policy | References sai scope bị từ chối; HTTP/history/WS thống nhất; client cũ vẫn đọc được |
| 2 — Shared bundle + hai host, 4–6 ngày | Parse gate, renderer boundary; giữ rich payload trong Swift; web sandbox/native bundle; theme/copy/resize | Agent tạo UI thật, reload thấy cùng snapshot ở hai client; UI state reset theo contract |
| 3 — State và action, 2–4 ngày | Host store, recycle panel, navigation, sources, local filters, mở form hiện có; dedup events | Click local không tạo run; remount giữ filter; cross-project/stale action bị từ chối; form không resolve hai lần |
| 4 — Nghiệm thu, 4–6 ngày | E2E, malformed/hang/crash tests, benchmark, feature flag, docs và rollback drill | Đạt gate trên cả hai nền tảng; build dev/release đều chứa assets offline |

MVP chỉ kết thúc sau giai đoạn 4. Trước khi sửa UI cập nhật
[RushDino Mock](https://claude.ai/artifact/F5Nvbv3AnkCTgNvWC4iAB5) với cùng luồng trên web/native, gồm loading, ready, parse
error, unsupported version, form pending/submitted/cancelled và renderer crash.
Sau khi thực thi thay đổi mới rebuild/restart dịch vụ bị ảnh hưởng và kiểm tra
health theo repository instructions; bản nghiên cứu này không đổi dịch vụ.

### Tiêu chí nghiệm thu đề xuất

1. Fixture hợp lệ render cùng dữ liệu trên web/macOS. Malformed, unknown component,
   version lạ, quá hạn mức và renderer crash đều để lại fallback dễ đọc.
2. Run thật với mock provider tạo panel, lưu SQLite, mở lại sau restart trên cả
   hai client; fallback vẫn copy/search được. Không rò payload giữa conversation.
3. Không có action gây side effect khi render/replay. Request sai scope, giả mạo
   bridge, navigation/script URL không được phép và stale form đều bị từ chối.
4. Form trả lời một lần, resume đúng run; submit lỗi giữ dữ liệu; cancel không
   submit values. Bài kiểm tra có cả web và macOS cùng mở một request.
5. Cuộn desktop/mobile/short window, focus/VoiceOver, theme, text selection và
   panel mở rộng đều dùng được. Kiểm tra không che footer/close controls.
6. Đo p50/p95 time-to-panel, fallback rate, token overhead, bundle size, RSS và
   idle cost. Mục tiêu ban đầu: không tạo WebView khi chưa có panel; với fixture
   nhỏ, p95 render sau khi nhận payload không quá 300 ms khi warm/1 giây khi cold
   trên máy benchmark được ghi rõ. Ngưỡng RSS phải được chốt sau giai đoạn 0.
7. Tập ít nhất 30 yêu cầu đại diện trên các model thực tế người dùng dùng; ghi
   tỷ lệ render lần đầu và độ đúng số liệu, không chỉ parse thành công. Mục tiêu
   thử nghiệm ban đầu ≥95% render lần đầu và 100% có fallback; chưa đo ở nghiên cứu này.
8. Thay đổi filter/checklist không gọi model, không tạo run và không mutate Task.
   Recycle/remount giữ local state; reload reset đúng contract; state của panel
   hoặc client khác không bị áp dụng nhầm. Event từ generation cũ bị bỏ qua.
9. Số liệu chuẩn đi qua binding; test cố ý cho model đề xuất số khác hoặc reference
   sai Project. UI và fallback vẫn dùng snapshot đã admit hoặc báo lỗi rõ ràng.
10. Benchmark cùng máy và cùng fixture ở trạng thái 0/1/2 panel, transcript 50
    message và 20 vòng mount/unmount. Đo cả app lẫn WebKit child processes, ghi
    RSS tăng thêm và phần còn lại sau teardown. Chốt ngưỡng memory sau prototype;
    không chọn B bằng giả định “native luôn nhẹ hơn”.

### Phạm vi file dự kiến khi triển khai

- Common/agent/server: các đường dẫn trong bảng tích hợp; thêm contract binding
  và projection ở service, không để renderer sở hữu quyền truy cập dữ liệu.
- Web: `web/src/features/intelligent-ui/` cho registry, runtime adapter, bridge,
  host và state store; Vite entry riêng tạo shared bundle dùng cho macOS.
- Native: `RushDinoCore` giữ PanelDocument và event models; `RushDinoMac` sở hữu
  WKWebView lifecycle/host; sửa ChatSocket/Models/ChatTranscript/ChatTurns đồng bộ.
- Packaging: `macos/Package.swift`, Xcode resource configuration và
  `scripts/build-and-run.sh` cùng lấy bundle có version từ một build artifact.
- B nếu được chọn: `NativePanelTree`, bridge adapter và SwiftUI component catalog
  có fixture parity riêng; không sửa enum AST upstream hoặc fork parser mặc định.
- Khi quyết định được kiểm chứng, bổ sung ADR và cập nhật ARCHITECTURE/schema/mock
  cùng implementation. Tài liệu này vẫn là đề xuất, không ghi tính năng đã tồn tại.

Các kiểm tra lúc triển khai: ba workspace checks trong CODING_STANDARDS; Bun
build/typecheck/lint và gateway tests; `swift test`; E2E có mock provider và
disposable `RUSHDINO_HOME`, lưu ảnh/log làm bằng chứng. Chạy benchmark trước/sau
vì renderer tác động memory/latency. Ưu tiên kiểm tra hành vi tích hợp, chỉ thêm
unit tests cho failure mode khó cô lập ở E2E.

## Sau MVP: progressive UI

Giữ riêng stream UI với stream lời đáp. Đề xuất event có `runId`, `messageId`,
`panelId`, `generationId`, `sequence` và vòng đời begin/delta/commit/abort. Khi
reconnect, tải snapshot đã commit; không nối delta cũ vào generation mới.
Panel đang parse chưa được có submit/action gây thay đổi dữ liệu.

Để làm được cần nối event từ provider/tool-argument stream qua agent runtime,
server và transport web. Web gateway hiện là HTTP adapter, nên phải bổ sung và
kiểm chứng transport stream có xác thực, cancellation/backpressure; native WS
cũng cần event mới. Giữ semantics `assistant_reset`, receipt và terminal run.
Không suy diễn rằng OpenUI parser hỗ trợ streaming thì hệ thống đã stream được.

Tách source updates, data patches và local view state. Node/state keys ổn định
trong cùng generation, source commit không ghi đè state người dùng nếu binding
không đổi. Khi replay không chạy lại side effects. Lỗi generation mới giữ panel
đã commit hoặc fallback; việc giữ UI cũ không cho phép dùng action đã hết scope.

Sau streaming, xem xét read-only live Query qua host API với version dữ liệu rõ
ràng; tiếp đến mới là native subset hoặc mini app tùy nhu cầu đã đo. Không mở
cả Query/Mutation, custom JS và hai renderer trong cùng lần triển khai đầu.

## Kiểm chứng của lần nghiên cứu này

Đã đối chiếu lại các điểm tích hợp với mã nguồn, kiểm tra local links, whitespace
và tổng ngày công của các giai đoạn trong tài liệu. Ở lượt nghiên cứu trước,
`cargo check --workspace` và `cargo test --workspace` thành công, Clippy bị chặn.
Ở lượt cập nhật kế hoạch này, cả ba lệnh được thử lại và đều dừng trước kiểm tra
bởi `sccache: Operation not permitted (os error 1)`; không coi kết quả trước là
kết quả kiểm chứng mới. Cần hoàn tất workspace checks khi môi trường cho phép.

Chưa cài OpenUI, chưa chạy prototype và chưa đo các mục tiêu nghiệm thu trên.
Chỉ cập nhật tài liệu kế hoạch; không có dịch vụ bị thay đổi để rebuild
hay restart trong lần này. Các workspace tests không chứng minh tích hợp OpenUI
hoạt động; đó là công việc của các giai đoạn triển khai đã nêu.
