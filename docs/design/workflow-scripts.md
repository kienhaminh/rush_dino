# Workflow gồm các script thực thi

Ngày: 2026-10-15. Trạng thái: **đã nối vào runtime schemaVersion 4; xem [ADR 0029](../adr/0029-script-workflow-runtime.md) và các kiểm thử tích hợp script_workflows**.

Cập nhật 2026-10-16: [ADR 0033](../adr/0033-remove-resource-budgets.md) đã bỏ mọi
budget chi phí và token. Những chỗ dưới đây nói về budget hay reserve/settle chi
phí không còn áp dụng; chi phí chỉ được ghi theo trace span.

## Mô hình đích

Workflow có hai chế độ thực thi: **cố định** và **linh hoạt**. Cả hai tổ chức
các script, quan hệ phụ thuộc, hợp đồng dữ liệu và validators để thực hiện một
phase. Project manager agent (PM) có thể tạo cả hai loại. Node tham chiếu một script cùng input/output; nó không
mặc định là một công việc được gán cho Agent của RushDino. Task vẫn sở hữu yêu
cầu, criteria, Project và tiến trình qua các phase.

Script có thể xử lý dữ liệu bằng code, gọi chương trình để đọc/phân tích code,
hoặc mở coding-agent session như Claude Code, Codex hay Antigravity. Một script
cũng có thể phối hợp nhiều thao tác này. Session là một phần của lần chạy script;
agent/tool/subagent bên trong session không tự biến thành node của workflow.

Các script có thể chạy nối tiếp hoặc song song theo dependencies. Output JSON
và artifact của script trước trở thành input có nguồn rõ ràng cho script sau.
Workflow với scripts, routing và checks thuần code không cần gọi model. Model
chỉ tham gia khi script hoặc controller thực sự cần suy luận.

```mermaid
flowchart TD
    T[Task: sửa một lỗi] --> P1
    subgraph P1[Phase 1: khảo sát và triển khai]
        A[scan.js: đọc code và thu dữ liệu] --> B[implement.js]
        B --> C[check.js: chạy checks và tổng hợp evidence]
        B -. gọi và chờ .-> S[Claude Code / Codex / Antigravity session]
        S -. kết quả và script mới .-> B
    end
    C --> R[Runtime nhận kết quả và continuation]
    R --> P2[Batch tiếp theo trong cùng phase]
    R --> D[Hoàn thành khi criteria có evidence]
```

Đây là ví dụ thiết kế, không phải trace đã chạy. Việc code có thể sinh kế hoạch
không có nghĩa mọi lần chạy phải có một lượt model lập kế hoạch.

## Hai chế độ Workflow

| Nội dung | Cố định (`fixed`) | Linh hoạt (`adaptive`) |
| --- | --- | --- |
| Khi phù hợp | Quy trình chuẩn đã biết: implement feature, tái hiện/sửa bug, kiểm thử và triển khai | Khám phá tính năng, đọc code, điều tra bug lạ chưa biết nguyên nhân hay số bước |
| Kế hoạch | Định nghĩa sẵn các bước, dependencies, nhánh/đường sửa được phép và validators | Bắt đầu từ mục tiêu, criteria và những bước khám phá đầu tiên; hình thành bước tiếp theo theo evidence |
| Tạo và điều chỉnh | PM tạo bản nháp; người dùng xem, duyệt và yêu cầu PM sửa thành version mới | PM lập nhóm script tiếp theo từ trạng thái, kết quả và validator feedback |
| Trong một run | Giữ version đã chọn; thực thi theo quy trình đó | Có thể thêm nhóm việc, tách việc và chọn hướng khác khi có bằng chứng mới |
| Tái sử dụng | Lưu trong thư viện; người dùng chọn dùng hoặc PM tự chọn khi được cho phép | Có thể tái sử dụng mục tiêu/hướng dẫn và validator policy; không giả định kế hoạch đã khám phá phù hợp mọi lần chạy |
| Hoàn thành | Các nhánh/bước bắt buộc và validator tổng thể đều đạt | PM đề nghị hoàn thành từ evidence; validator tổng thể quyết định thành phẩm có đạt hay chưa |

Chế độ cố định giữ nguyên quy trình ở cấp workflow. Một script trong đó vẫn có
thể mở coding-agent session tự khám phá cách thực hiện bước được giao. Điều đó
không cho phép session bỏ bước kiểm thử, đổi dependencies hay tự bỏ validator
của quy trình. Nếu có nhánh có điều kiện hoặc lượt sửa sau kiểm tra, điều kiện
và giới hạn của chúng phải thuộc version đã chọn.

Chế độ linh hoạt không cần biết tổng số bước từ đầu. PM có thể mở rộng khám phá,
tăng hoặc giảm mức song song trong giới hạn được cấp, đổi giả thuyết và tạo script
cho các bước chưa dự kiến. Người dùng vẫn nhìn được các nhóm việc đã phát hiện,
lý do đổi hướng, kết quả và validator reports; không hiển thị phần trăm dựa trên
một tổng số bước chưa biết.

Chỉ có hai chế độ; việc một script cố định gọi session có cách làm linh hoạt
không tạo thêm một loại workflow thứ ba.

## Thư viện, duyệt và lựa chọn quy trình

PM sở hữu việc soạn workflow và validator specifications. Người dùng xem mục
đích, các bước, loại executor, dữ liệu truyền giữa bước và tiêu chí kiểm tra;
có thể yêu cầu PM sửa rồi duyệt một version cụ thể. Việc tạo được bản nháp
không mặc nhiên cấp quyền xuất bản hoặc thực thi ngoài quyền người dùng đã giao.
Chính sách review quyết định version nào được dùng; không bắt duyệt lại từng
lần chạy nếu version đã được phép tái sử dụng.

Tách trạng thái bản nháp/đã duyệt với khả năng **bật/tắt để lựa chọn**. Workflow
bị tắt không được PM tự chọn cho run mới. Bật/tắt hoặc chỉnh catalog không tự
đổi version của run đang chạy; dừng run là hành động riêng. Bản sửa của workflow
cố định không thay đổi lịch sử hay kế hoạch đang thực thi.

Task lưu cách người dùng muốn lựa chọn quy trình:

- **Chỉ định:** dùng workflow/version mà người dùng chọn. PM không tự chuyển
  từ quy trình cố định sang linh hoạt khi gặp lỗi; đi theo đường sửa đã định
  nghĩa hoặc báo cần điều chỉnh.
- **Tự chọn:** PM chọn trong các workflow được phép và đang bật, hoặc đề xuất
  workflow linh hoạt khi không có quy trình phù hợp. Quyết định và lý do chọn
  được ghi lại.
- **Khám phá linh hoạt:** PM bắt đầu từ mục tiêu và criteria, không ép Task đi
  theo các workflow cố định đã cài. Thư viện vẫn có thể cung cấp scripts/hướng
  dẫn tham khảo mà không trở thành kế hoạch bắt buộc.

Ba lựa chọn trên là cách chọn quy trình, không phải ba chế độ workflow. Khám
phá linh hoạt vẫn giữ validators, phạm vi Project và giới hạn thực thi. Những
bước như triển khai production vẫn nằm trong quyền thực thi người dùng đã giao;
việc duyệt một sơ đồ quy trình không tự tạo thêm quyền triển khai.

## Validator bắt buộc ở hai cấp

**Mọi node có node validator; mọi workflow có workflow validator**, ở cả hai chế
độ. Một nhóm việc sinh thêm cũng phải khai báo validator cho từng node trước
khi được admit. Script source, validator specification, criteria và input
evidence đều gắn với version/attempt cụ thể.

Node validator kiểm tra output/artifact thực tế của node theo hợp đồng và tiêu
chí của bước đó. Workflow validator kiểm tra thành phẩm tích hợp theo mục tiêu
và criteria của toàn workflow; nó không chỉ cộng số node thành công. Ví dụ,
unit tests đạt chưa chứng minh feature đáp ứng yêu cầu hoặc bản triển khai dùng
đúng candidate đã được kiểm thử.

Validator có thể là script thuần code, agent đánh giá độc lập hoặc tổ hợp cả
hai. Kiểm tra JSON Schema là một phần của hợp đồng dữ liệu, không tự thay thế
kiểm tra chất lượng nội dung. Executor có thể tự kiểm tra trong quá trình làm,
nhưng runtime chạy validator đã pin và sở hữu verdict cuối; lời tự nhận đã xong
hoặc exit code 0 của script không đủ để mở bước phụ thuộc.

```mermaid
flowchart LR
    N[Script của node] --> O[Output và artifacts ứng viên]
    O --> V[Node validator]
    V -->|Đạt| NX[Node phụ thuộc]
    V -->|Không đạt hoặc chưa kết luận| F[Feedback để sửa hoặc chờ xử lý]
    NX --> W[Thành phẩm workflow]
    W --> WV[Workflow validator]
    WV -->|Đạt| DONE[Workflow hoàn thành]
    WV -->|Không đạt hoặc chưa kết luận| F
```

Hợp đồng validator cần có:

- Criteria rõ ràng, nguồn evidence cần đọc và phương pháp kiểm tra. Verdict
  gồm `passed`, `failed` hoặc `inconclusive`, kèm summary, evidence references
  và tiêu chí chưa đạt; lỗi/timeout/thiếu evidence không được tự coi là đạt.
- Output còn ở dạng ứng viên cho tới khi node validator đạt. Node downstream
  chỉ nhận output đã được chấp nhận. Controller/validator có thể đọc evidence
  thất bại để lập đường sửa; đó không phải output thành công cho bước thường.
- Evidence/check results gắn với đúng output hoặc candidate digest. Artifact
  đổi thì kiểm tra cũ không còn đủ để chấp nhận artifact mới.
- Workflow cố định giữ validators và thresholds của version đã duyệt. Workflow
  linh hoạt được tạo validators cho bước mới theo criteria được giao; executor
  không được làm nhẹ criteria/validator để biến một kết quả thất bại thành đạt.
- Khi không đạt: fixed chạy đường sửa/retry đã khai báo, nếu không có thì chờ
  điều chỉnh; adaptive dùng feedback để tạo nhóm sửa hoặc khám phá mới. Cả hai
  bị giới hạn số lượt sửa, ngân sách và deadline. Unknown effects vẫn phải đối
  soát trước khi có thể chạy tiếp.

Trạng thái cần phân biệt thực thi script với xác minh output: script xong còn
phải chờ validator, sau đó node mới được xem là đạt. PM có thể đề nghị kết thúc
workflow linh hoạt, nhưng chỉ runtime được chuyển sang hoàn thành khi workflow
validator đạt, các validators bắt buộc vẫn hợp lệ và children bắt buộc đã settle.

## Sinh bước tiếp theo dựa trên trạng thái thực tế

Coding agent được phép tạo script cho bước hoặc phase tiếp theo trong phạm vi
được giao. Script đang chạy thu các file đó thành artifact và trả một đề xuất
tiếp tục gồm script references, inputs, dependencies, mục đích và checks.

Runtime kiểm tra và ghi nhận nhóm bước mới trước khi launch. Khi đề xuất hợp lệ
và nằm trong quyền/budget đã cấp, runtime có thể tự chạy; không thêm một lần xin
phép người dùng cho mỗi script. Một file vừa được sinh chưa tự trở thành một
execution, và việc sửa file không được thay đổi code của attempt đã được admit.

Một nhóm bước mới có thể tiếp tục cùng phase hoặc bắt đầu phase tiếp theo.
Để tiếp tục cùng phase cần bổ sung danh tính của từng nhóm và liên kết kết quả
giữa các nhóm; controller Task hiện tại mới có một graph cho mỗi phase.
Không gắn nhãn một nhóm là phase mới chỉ để né việc giữ đúng danh tính phase.
Topology và source của nhóm đang chạy được giữ nguyên; kết quả sinh thêm việc
sẽ đi vào nhóm tiếp theo. Quan hệ giữa script đề xuất và script đã admit phải
truy ngược được bằng IDs và nội dung bất biến.

Workflow cố định giữ các bước và validators bắt buộc; công việc bổ sung chỉ nằm
trong script/session hoặc đường mở rộng đã khai báo của quy trình. Thay topology
đã duyệt cần một version mới. Workflow linh hoạt cho phép lập thêm nhóm script
theo evidence thực tế, đồng thời giữ mục tiêu và criteria đã được giao.

## Hợp đồng thực thi

| Đối tượng | Trách nhiệm |
| --- | --- |
| Task | Yêu cầu, criteria, Project và giới hạn tổng |
| Workflow definition | Chế độ fixed/adaptive, script recipes hoặc planning policy, dependencies, contracts và workflow validator |
| Phase | Một lần áp dụng Workflow; gồm một hoặc nhiều nhóm script đã được admit |
| Node | Một vị trí chạy script trong nhóm; input đã ràng buộc, source đã pin và node validator |
| Script artifact | Nội dung script có version/digest, có thể do người dùng hoặc agent tạo |
| Node attempt | Một lần chạy script với source/input bất biến, effects và kết quả riêng |
| Coding-agent session | Một execution con được script mở để giao mục tiêu cho coding agent |
| Validator report | Verdict và evidence kiểm tra đúng output/candidate của một node hoặc workflow |

Những chi tiết cần có trong hợp đồng mới:

- Pin source bằng artifact/digest, cùng entrypoint, runtime, input/output schema,
  dependencies, timeout và retry policy. Tránh đọc lại tùy ý một file đã đổi
  trên đĩa khi bắt đầu hoặc khôi phục attempt.
- Truyền JSON nhỏ trực tiếp; dữ liệu lớn dùng artifact reference. Kiểm tra scope,
  digest và schema của output trước khi mở bước phụ thuộc. Script source dùng
  ở bước sau cũng là artifact cần được kiểm tra và admit trước khi chạy.
- Coding-agent launch trả execution/session handle và outcome có cấu trúc.
  Runtime liên kết Task → phase → nhóm → node attempt → script execution → session,
  sở hữu cancellation/restart và thu hồi các child còn sống.
- Một script chờ session dài không giữ slot dùng để launch child, tránh hết
  concurrency vì parent đang chờ. Source/input đã pin và receipt là căn cứ
  phục hồi; không giả định có thể khôi phục JavaScript stack tùy ý.
- Mọi child nằm trong quyền, deadline và budget cha. Phân biệt Task sản phẩm
  với command-task chứa grants của supervisor; phải có binding giữa hai ID.
- Kết quả script không được báo thành công khi child còn running/unknown hoặc
  một lệnh bắt buộc đã thất bại. Retry không được lặp side effect chưa đối soát.
- Checks thuần code dùng evidence từ dữ liệu/check execution thực tế. Việc
  script kết thúc hoặc agent nói đã xong không tự chứng minh criteria đạt.
  Validator là bắt buộc; model verification là một lựa chọn khi cần đánh giá
  ngữ nghĩa, không phải điều kiện để mọi node phải gọi LLM.

## Nền tảng đã có và khoảng trống

| Phần hiện tại | Có thể dùng lại | Cần bổ sung |
| --- | --- | --- |
| [Graph v2/v3](../../crates/common/src/orchestration/graph.rs) | Dependencies, typed dataflow, revisions và attempts | Hợp đồng node dạng script trong version mới; giữ nguyên ý nghĩa run cũ |
| [Task controller](../../crates/server/src/orchestration/task_dispatch.rs) | Định tuyến theo outcome, giới hạn và phục hồi phase thất bại | Kế hoạch bằng script, routing/checks không bắt buộc LLM, nhiều nhóm trong một phase |
| [exec.script](../../crates/server/src/commands/script/commands.rs) và [host](../../crates/server/src/commands/script/mod.rs) | Source/input artifacts, command receipts và child outcomes | Binding với workflow attempt và kết quả JSON/artifact dành cho node |
| [JS worker production](../../crates/supervisor/src/script.rs), [bridge](../../crates/supervisor/src/bridge.js) | JavaScript có giới hạn, `rd.call`/`rd.emit` và giá trị `return` | Ánh xạ outcome sang node; [task channel](../../crates/server/src/commands/channel.rs) hiện chặn nested `exec.script`, `exec.task`, `execution.verify` |
| [Coding-agent adapters](../../crates/server/src/coding_agents/mod.rs) | Claude Code/Pi session lifecycle và structured events | Command gọi coding agent từ script với scope/correlation; adapters thực thi cho Codex/Antigravity |
| [System broker](../../crates/server/src/system_broker.rs) | Điểm kiểm soát execution | Giữ guard cũ; command `coding_agent.run` có interface riêng xác minh workflow/attempt/Project |

Worker hiện tại chạy JavaScript, không phải Bun/Node với toàn quyền filesystem,
network hay imports. Có thể khởi đầu bằng JavaScript điều phối qua command catalog;
Python/Bash hoặc chương trình khác đi qua process execution đã quản lý. Nếu muốn
TypeScript hoặc package imports, phải chọn thêm hợp đồng build/dependency rõ ràng.

`exec.script` hiện trả execution handle trước, rồi cung cấp `completion`, `value`,
`emitted` và kết quả từng child call qua `execution.get`/`execution.wait`. Một process
session có thể tiếp tục tồn tại sau khi script kết thúc. Workflow adapter chờ
các children bắt buộc và validate output trước khi settle node; không thay đổi ngầm
hợp đồng script/process hiện có. Raw `exec.process` cũng chưa tương đương coding-agent
session: còn thiếu adapter protocol, outcome và quyền network tương ứng.

`scripts/headless-js-worker` là prototype thử tính khả thi; không dùng nó làm điểm
tích hợp production hoặc suy hợp đồng output hiện tại từ bridge của prototype.

Hướng này thay thế đề xuất dùng `coding_agent` làm capability riêng của node
trong [thiết kế execution scopes](workflow-execution-scopes.md): node mới chạy
script, còn coding-agent session được script gọi. Các ràng buộc về scope, evidence,
parent-child lifecycle và nhóm kế tiếp của thiết kế đó vẫn áp dụng.

## Thứ tự tích hợp và kiểm chứng

1. Nối một script node thuần code vào graph engine: dataflow, JSON output,
   artifacts, timeout, cancellation và restart; chạy được khi không có provider.
2. Thêm command cho script gọi adapter coding agent; trước hết dùng các adapter
   đã thực thi được, rồi bổ sung Codex/Antigravity theo cùng hợp đồng outcome.
3. Đưa script sinh thêm và continuation qua admission thành batch tiếp theo
   trong cùng phase với danh tính/evidence bền vững.
4. Chuyển catalog/planner và UI sang script source/executor/inputs/outputs;
   bổ sung fixed/adaptive, review/version, bật/tắt lựa chọn, Task selection policy
   và validator reports; session hiện như child execution, không phải bắt chọn
   Agent cho mọi node. Mỗi bước tích hợp phải có validators tương ứng trước
   khi coi runtime mới là đầy đủ.

Acceptance phải chứng minh: chuỗi xử lý dữ liệu không gọi model; script mở session
và truyền đúng kết quả cho node sau; script mới giữ đúng source đã pin; cùng phase
có thể nhận nhóm bước mới mà không mất lịch sử; invalid output/child failure không
mở bước sau; cancel/restart không lặp tác động chưa rõ; budget gốc vẫn ràng buộc
children; run v2/v3 cũ vẫn đọc và chạy theo hợp đồng cũ.

Acceptance bổ sung: PM tạo được cả fixed và adaptive; người dùng duyệt version
fixed và yêu cầu sửa qua PM; workflow đã tắt không bị tự chọn; Task yêu cầu adaptive
không bị ép về fixed; workflow cố định không tự đổi topology khi chạy; adaptive
phát hiện số bước khác nhau theo kết quả thực tế; thiếu hoặc lỗi node validator
không mở bước sau; tất cả node đạt nhưng thành phẩm không đạt workflow validator
thì workflow chưa hoàn thành; executor không được tự làm nhẹ validators; sửa
artifact làm evidence cũ hết hiệu lực; không cần duyệt lại mỗi nhóm adaptive
đang nằm trong scope và giới hạn đã cấp.

Runtime schema 4 triển khai catalog fixed/adaptive, approvals, script execution,
validators và batch continuation. Claude Code/Pi dùng các adapter hiện có;
Codex/Antigravity chưa có adapter session thực thi trong thay đổi này.
Kiểm chứng API nằm ở `crates/server/tests/it/script_workflows.rs`; browser smoke
nằm ở `web/scripts/smoke-script-workflows.mjs`.
