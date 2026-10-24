# Workflow cố định, thực thi động và tracking coding agents

Ngày: 2026-10-14. Trạng thái: **đề xuất thiết kế, chưa triển khai**. Đây là kết quả đối chiếu source RushDino với Pi và Claude Code, không phải xác nhận runtime mới đã hoạt động. Checkout đang có các thay đổi Task/Process song song; các ghi nhận dưới đây chỉ đúng tại thời điểm khảo sát.

Cập nhật triển khai: lớp structured events/traces cho Claude, hooks theo run và Pi RPC adapter đã được bổ sung; xem [hợp đồng và kiểm chứng](../coding-agent-observability.md). Các phần nested scope, fixed/adaptive modes và work-map UI bên dưới vẫn là đề xuất. Bảng khảo sát giữ nguyên để mô tả trạng thái trước thay đổi.

Cập nhật định hướng 2026-10-15: [Workflow gồm các script thực thi](workflow-scripts.md)
chốt mô hình node chạy script; coding-agent session do script gọi. Hướng này thay
thế đề xuất capability `coding_agent` trực tiếp trong node ở tài liệu dưới; các
ràng buộc scope, evidence, lifecycle và nhóm bước kế tiếp vẫn được giữ.

Cập nhật 2026-10-16: [ADR 0033](../adr/0033-remove-resource-budgets.md) đã bỏ mọi
budget chi phí và token. Các phần dưới nói về budget của root bao trùm scope con
hay reserve/settle tại leaf không còn áp dụng; scope chỉ còn giới hạn attempt,
số node, kích thước và thời gian chạy.
Thiết kế mới cũng chốt hai chế độ fixed/adaptive do PM tạo, lựa chọn quy trình
theo ý người dùng, version có thể duyệt/tái sử dụng và validator bắt buộc cho
từng node lẫn toàn workflow. Phần mô tả lịch sử bên dưới không có nghĩa node mới
được bỏ validator hoặc một run adaptive phải theo workflow cố định trong catalog.

## Quyết định khuyến nghị

Giữ durable graph engine của RushDino. Bổ sung **phạm vi thực thi lồng nhau** để một bước cố định có thể chứa công việc động. Tách rõ:

1. **Quy trình:** những bước, quan hệ phụ thuộc và điều kiện hoàn thành do RushDino cam kết thực thi.
2. **Công việc động:** các đầu việc agent phát hiện, thay đổi và giao tiếp trong một phạm vi được giao.
3. **Dấu vết thực thi:** tool calls, sessions, subprocesses và bằng chứng đã quan sát.

Một hình đồ thị có thể trình bày cả ba lớp, nhưng không được dùng dữ liệu suy đoán từ log để điều khiển scheduler.

Hai chế độ cấu hình là **cố định** và **linh hoạt**. Một quy trình cố định chứa bước linh hoạt là mô hình kết hợp; không cần engine thứ ba.

## RushDino hiện có gì?

| Khả năng | Bằng chứng triển khai | So với nhu cầu |
| --- | --- | --- |
| Graph và dataflow tường minh | [WorkflowGraph](../../crates/common/src/orchestration/graph.rs): schema v2/v3, `dependsOn`, JSON Pointer mappings, tối đa 32 nodes và concurrency 4 | Phù hợp làm khung quy trình cố định |
| Revision bất biến | [Graph commands](../../crates/server/src/orchestration/workflow_store/graph/commands.rs): `revise` nhận toàn graph, chỉ ở draft/settled-paused/failed và không có running/unknown attempt | Chưa phải lập kế hoạch tăng dần trong lúc chạy |
| Kết quả theo revision | [Dispatch](../../crates/server/src/orchestration/workflow_store/graph/dispatch.rs): chọn attempts theo revision hiện tại | Không thể đổi graph rồi mặc nhiên coi kết quả revision cũ còn hợp lệ |
| Templates | [Template service](../../crates/server/src/orchestration/workflow_templates.rs): pin version khi launch, validate input, instantiate graph mới | Run tạo từ template vẫn được revise theo luật legacy; pin template chưa khóa topology của run |
| Tool loop trong node | [Workflow sessions](../../crates/agent/src/engine_workflow_sessions.rs): bounded ReAct, checkpoint, tool snapshot, typed output | Đã có một mức động bên trong node |
| Giao việc từ node | Cùng file chặn `coding_agent`, `command`, `delegate`, `spawn_agents`, `task`, `workflow`, `request_user_input` | Chưa hỗ trợ node tự dùng Pi/Claude hoặc mở child workflow |
| Task và phase | [Task service](../../crates/server/src/orchestration/task.rs), [ProcessDefinition](../../crates/server/src/orchestration/process.rs), [ADR 0028](../adr/0028-task-process-phases.md) | Nền tảng phù hợp cho định tuyến và kế hoạch theo kết quả, nhưng đang được tích hợp |
| Script orchestration | [exec.script](../../crates/server/src/commands/script/mod.rs): source/input bất biến, `rd.call`, lưu child request và outcome | Đã có nền tảng tương tự cách ghép calls bằng code; không cần thêm một JS runtime chỉ để giống Pi |
| Coding agent | [Dispatch](../../crates/server/src/coding_agents/mod.rs) chỉ chạy Claude Code; [tool schema](../../crates/agent/src/tools/coding_agent.rs) cũng chỉ nhận Claude | Chưa có Pi executor |
| Quan sát Claude | [Claude runner](../../crates/server/src/coding_agents/claude_code.rs) rút `tool_use` thành tối đa 60 dòng, mỗi dòng 160 ký tự; kết quả tối đa 12.000 ký tự | Mất IDs, quan hệ cha-con, tool results và lifecycle từng đầu việc |
| Traces/UI | [Workflow trace](../../crates/server/src/orchestration/workflow_trace.rs), [MessageTrace](../../web/src/features/chat/MessageTrace.tsx), [WorkflowGraph](../../web/src/features/workflows/WorkflowGraph.tsx) | Đã có tree/timeline và fixed DAG; thiếu liên kết semantic work items và child scopes |

Ở lần kiểm tra đầu, `orchestration.rs` khai báo `task_dispatch` nhưng file module chưa xuất hiện. Khi rà lại, [task_dispatch.rs](../../crates/server/src/orchestration/task_dispatch.rs) đã được tạo với task loop, quyết định continue/complete và xử lý interruption. File còn đang được bổ sung; chưa xác minh toàn bộ route/launch/recovery bằng runtime. Không suy từ ADR/tests rằng phase controller đã hoàn thiện. `CONTEXT.md` cũng không có trong checkout. Đây là giới hạn của snapshot khảo sát, không phải yêu cầu sửa các thay đổi đang được làm ở chat khác.

Hai khái niệm đang cùng dùng từ Task cần giữ riêng: Task sản phẩm trong `/api/tasks` và command-task chứa quyền/process của supervisor. Cần một binding rõ ràng giữa chúng, không thay thế ID của nhau.

## Nên học gì từ Pi?

| Học từ Pi | Áp dụng vào RushDino |
| --- | --- |
| Quyết định tiếp theo sau khi có kết quả | Chỉ lập nhóm việc kế tiếp; không bắt biết hết số bước khi nhận task |
| Context/tools thay đổi tại ranh giới lượt | Chọn tập tool đang hiển thị trong phạm vi capability đã được cấp và pin version |
| Skill/template/extension có vai trò khác nhau | Skill cho cách làm; fixed definition cho quy trình; adapter/tool cho thực thi |
| Tools có thể ghép bằng code | Tận dụng `exec.script`/`rd.call`, bổ sung correlation; không biến mọi dòng script thành workflow node |
| Parent chọn single/parallel/chain | Cho controller giao việc có giới hạn và nhận kết quả rõ ràng |
| Lifecycle events là điểm quan sát | Chuẩn hóa events ngay tại adapter, trước khi rút gọn thành văn bản |

Đây là đề xuất áp dụng từ [nghiên cứu Pi](../research/pi-dynamic-workflows.md), không phải khẳng định Pi cung cấp cùng một durable DAG scheduler. Giữ những bảo đảm RushDino đang có: input/output schema, version pinning, command receipts, scope, budget, cancellation và unknown-effect reconciliation.

## Mô hình thực thi

### Đối tượng và quyền sở hữu

| Đối tượng | Sở hữu |
| --- | --- |
| Task | Yêu cầu của người dùng, criteria, Project và budget gốc |
| Workflow definition | Cách làm tái sử dụng, version bất biến, chế độ fixed/adaptive |
| Execution scope | Một lần thực thi trong Task hoặc dưới một node attempt; owner, quyền, state, output contract |
| Node attempt | Một lần thực thi một bước, gồm inputs đã chốt và effects của lần đó |
| Work item | Đầu việc được khai báo/quan sát trong một scope; không mặc nhiên là scheduler node |
| Activity/span | Thực thi tool, model, subprocess và thời gian thực tế |

Execution scope là quan hệ/lifecycle bổ sung quanh runtime hiện có, không phải hệ thống scheduling độc lập. Chỉ Task gốc xuất hiện trong Agent inbox; công việc con nằm trong phần mở rộng của nó.

### Cố định

Definition pin topology, contracts, executor policy và gates. Agent không được bỏ bước, đổi dependencies hay criteria của khung này. Nhánh có điều kiện hoặc quy tắc sửa-sau-test phải được khai báo trước; retry là attempt mới của bước được phép, không tự biến DAG thành chu trình.

Mỗi bước vẫn có thể là một autonomous agent session. Cố định quy trình không đồng nghĩa ép agent dùng một chuỗi tool cố định.

### Linh hoạt

Scope bắt đầu bằng mục tiêu, criteria và phạm vi quyền; có thể chỉ biết bước khám phá đầu tiên. Controller chọn một trong các quyết định có cấu trúc: lập nhóm việc tiếp, chờ kết quả, hỏi người dùng, báo bị chặn, hoặc đề nghị hoàn thành.

Khuyến nghị bản đầu dùng **các nhóm việc kế tiếp có graph bất biến**, tái sử dụng hướng Task/phase của ADR 0028. Controller đọc kết quả nhóm trước rồi tạo nhóm sau. Đây là cách đạt số bước không biết trước mà chưa phải thay thuật toán revision của graph đang chạy.

Controller chỉ quyết định lập kế hoạch; dispatcher hiện tại vẫn claim và chạy nodes. Quyết định, input evidence, version definition và child execution intent phải được lưu trước khi launch. Việc chờ child không giữ worker slot. Kết quả cũ được truyền bằng artifact/output reference có digest, không giả lập thành attempt thành công của revision mới.

Output reference giữa các nhóm là hợp đồng mới cần triển khai: trỏ tới output bất biến của một attempt đã thành công, kèm Task/scope sở hữu, workflow revision, attempt ID, schema version và digest. Khi admit nhóm nhận, server kiểm tra quyền đọc trong scope, sự tồn tại và digest, rồi pin reference vào inputs. Evidence bị thu hồi hoặc superseded không được tự thay bằng bản mới; phải đánh giá lại và ghi quyết định mới. Evidence không còn truy cập được thì nhóm nhận chưa được chạy.

Giới hạn: cách làm theo nhóm tạo điểm chờ giữa các nhóm. Nếu đo được đây là nút thắt, bổ sung append/patch pending nodes sau. Khi đó cần stable node-execution identity và input lineage; không mở quyền `revise` khi running rồi hy vọng kết quả cũ vẫn dùng được.

### Lồng trong node cố định

```mermaid
flowchart TB
  T[Task: sửa lỗi đăng nhập] --> A
  subgraph F[Workflow cố định]
    A[Phân tích] --> B[Triển khai] --> C[Kiểm chứng] --> D[Bàn giao]
  end
  B -. mở scope con .-> S
  subgraph S[Scope linh hoạt của bước Triển khai]
    E[Đọc auth flow] --> H[Phát hiện lỗi refresh token]
    H --> I[Sửa logic]
    H --> J[Thêm regression test]
    I --> K[Chạy kiểm tra]
    J --> K
  end
```

Đồ thị bên trong là ví dụ minh họa, không phải trace đã chạy. Scope con không được tự hoàn thành bước Kiểm chứng hoặc bỏ qua Bàn giao ở khung cha. Node cha chỉ thành công sau khi child đã kết thúc, output hợp lệ và gate của node đạt. Child báo xong nhưng còn process/child run sống thì chưa đủ.

Có hai cách thực thi scope linh hoạt:

- **RushDino điều phối:** controller tạo các nhóm nodes; scheduler hiện tại quản lý chúng.
- **Pi/Claude điều phối:** giao một mục tiêu cho coding agent; adapter theo dõi việc bên trong. RushDino quản lý run và boundary của nó, không đồng thời schedule lại từng tool/subagent của coding agent.

## Thay đổi hợp đồng tối thiểu

Đề xuất version graph mới khi thêm capability; giữ nguyên parsing và ý nghĩa của v2/v3.

- `subworkflow`: node mở child scope từ một definition/version đã pin. Nó có input/output schema, budget/deadline con và completion policy. Có trạng thái chờ child bền vững.
- `coding_agent`: node giao mục tiêu trực tiếp cho một adapter (`pi` hoặc `claude-code`) với authority/budget đã chốt. Không đi đường vòng bằng cách mở toàn bộ `BLOCKED_TOOLS` của `agent_session`.
- `agent_session` hiện tại tiếp tục là tool loop nội bộ. Khi cần giao việc trong native scope, cung cấp API scope-local do controller quản lý, không trao quyền quản trị mọi Workflow/Task.

Phác thảo dưới đây **chưa phải JSON hợp lệ với API hiện tại**, chỉ chốt trường cần thiết:

```json
{
  "id": "implement",
  "capability": "subworkflow",
  "definition": { "id": "adaptive-coding", "version": 1 },
  "scopePolicy": {
    "planningMode": "adaptive",
    "executor": "pi",
    "inheritAuthority": true,
    "completion": "validated_output_and_gate"
  }
}
```

`inheritAuthority` nghĩa là giao phần quyền nằm trong quyền cha; child không tự cấp thêm quyền. Các knobs thực tế nên là allowlists/ranges do server kiểm tra, không tin boolean do model gửi. Cùng Task chia sẻ trần concurrency, deadline và spend. Parent rollup từ ledger con; không tính lại chi phí một lần ở parent và một lần ở child.

Process catalog có thể hỗ trợ `mode: fixed | adaptive`: fixed trỏ một template/version; adaptive lưu purpose, instructions, criteria và planner policy. UI thống nhất catalog, nhưng không ép các legacy template runs đổi semantics. Definition được pin khi scope được admit; sửa catalog chỉ áp dụng run mới.

Khi task mơ hồ cần hỏi người dùng, child phát một yêu cầu có cấu trúc lên scope cha và chuyển `waiting_for_input`; Main dùng input broker hiện có để hỏi. Trả lời được chuyển đúng child binding, không mở một phiên hỏi độc lập mất liên kết.

## Tracking: quan hệ nào có thể tin được?

| Quan hệ | Nguồn | Ý nghĩa |
| --- | --- | --- |
| `contains` | Runtime binding/session-parent | Scope hay tool call chứa một execution khác |
| `depends_on` | Definition/graph đã admit | Scheduler phải chờ predecessor |
| `reported_depends_on` | Task tool hoặc work-item API của external agent | Agent đã khai báo dependency; không tự trở thành gate của RushDino |
| `spawned_by` | Parent tool-call ID hoặc wrapper launch binding | Công việc nào tạo child |
| `produces` / `consumes` | Artifact/output ID có nguồn | Dữ liệu đầu ra/đầu vào |
| `retry_of` / `supersedes` | Runtime command đã ghi nhận | Lần thử mới hoặc thay kế hoạch |
| `inferred` | Phân tích mô tả bằng model, nếu bật | Chỉ là gợi ý hiển thị; mặc định không dùng cho scheduling |

Thứ tự xuất hiện, tên file giống nhau, hoặc một tool chạy sau tool khác không chứng minh dependency. Không cố khôi phục suy nghĩ ẩn của model. Muốn có bản đồ đầu việc có nghĩa, agent phải khai báo work item hoặc sử dụng task primitives có schema mà adapter hiểu được.

### Event envelope đề xuất

```json
{
  "schemaVersion": 1,
  "eventId": "producer-epoch:sequence",
  "source": { "provider": "pi", "version": "detected", "sessionId": "external-session" },
  "kind": "tool.started",
  "sequence": 18,
  "observedAt": "RFC3339",
  "binding": { "scopeId": "scope", "nodeAttemptId": "attempt" },
  "entity": { "toolCallId": "call-1/2", "parentToolCallId": "call-1" },
  "workItemId": null,
  "evidence": { "origin": "observed", "payloadRef": "redacted-artifact" }
}
```

Binding được collector gắn từ launch handle đáng tin, không lấy scope/quyền từ payload của external agent. Namespace IDs theo provider, scope, session và producer epoch. Giữ cả sequence của nguồn nếu có và receipt cursor của server. Khi nguồn không có event ID, sinh ID một lần lúc ghi journal; không dùng mỗi `(agent_id,event_kind)` vì agent có thể được resume nhiều lần.

Adapter chuẩn hóa stream/hook vào event journal và cập nhật projection trong giao dịch có dedupe. Các views dùng projection có thể dựng lại; raw payload được giới hạn, lọc secrets và lưu theo retention phù hợp. Sự kiện mất/thừa/out-of-order cần hiện `partial`/`unknown`, không tự gán thành công. Việc đổi timestamp thành chuỗi tuần tự trên UI không được tạo cạnh nhân quả giả.

Một span tree phù hợp với containment nhưng không biểu diễn được nhiều predecessors. Dùng trace spans hiện có cho lifecycle; thêm typed relation records/work-item projection cho dependencies. Liên kết bằng IDs, không tạo một trace database thứ hai.

## Adapter Pi

Cho Rust host, dùng subprocess RPC hoặc JSONL; chọn RPC khi cần steer/abort/follow-up. `prompt` được chấp nhận chưa nghĩa là xong; cần theo lifecycle đến `agent_settled` và xử lý process exit. [RPC](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/rpc.md)

Thu `tool_execution_start/update/end`, `message_end`, retry/compaction và settlement. `toolCallId` nối lifecycle. Custom session entries có `entry_appended`, phù hợp cho khai báo work item. [JSON events](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/json.md)

Nested calls qua `ctx.executeTool()` có `parentToolCallId`; đây là quan hệ trong runtime, không tự nối mọi child `pi` process. [Extension types](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/src/core/extensions/types.ts) và [JSON serializer](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/src/modes/json-event.ts).

Cài observer bằng đường dẫn extension cho từng invocation: `pi --mode rpc --extension <rushdino-observer>`. Explicit extension paths chỉ áp dụng process hiện tại. [CLI](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/cli.md)

Đề xuất implementation:

1. Stream adapter lấy events sẵn có; observer chỉ thêm semantic work items và coverage, tránh duplicate toàn bộ tool events.
2. Đăng ký tool nhỏ để khai báo `work_item.create/update/link/complete`; lưu custom entry để resume có bằng chứng.
3. Wrapper subagent truyền scope/session correlation và extension path cho từng child process. Parent observer một mình không nhìn xuyên subprocess.
4. Tool tự chạy công việc mà không emit child events được hiển thị là một hoạt động opaque; coverage ghi rõ giới hạn.
5. Pin adapter với CLI capability/version đã kiểm tra. Không tự chạy code extension do model vừa sinh với quyền cao hơn scope.

Pi chưa có trên PATH của môi trường khảo sát; chưa cài, chạy model hoặc thử observer thực tế.

## Adapter Claude Code

[Memo nguồn chính thức](../research/claude-code-workflow-hooks.md) phân tích payload và giới hạn. Local CLI đã kiểm tra bằng `--version`/`--help`: **2.1.295**, có `--settings`, `--include-hook-events`, `--forward-subagent-text`. Chưa chạy nhiệm vụ model.

Đề xuất thay đổi trên runner hiện tại:

1. Giữ `--input-format stream-json --output-format stream-json --verbose`; bảo toàn tool IDs/results và `parent_tool_use_id` thay vì chỉ tạo activity strings. Parent links lấy từ complete messages, không suy từ đoạn text. [Headless](https://code.claude.com/docs/en/headless)
2. Inject hooks theo invocation bằng `--settings <run-file>` và giữ chính sách `--setting-sources ''`; không sửa global settings. Những event cần payload semantic được chuyển qua helper ghi journal/IPC cục bộ. Managed policy vẫn có thể giới hạn hooks. [CLI reference](https://code.claude.com/docs/en/cli-reference), [Settings](https://code.claude.com/docs/en/settings)
3. Theo dõi tools, subagents, task lifecycle và stop/error bằng các hooks được phiên bản hỗ trợ. Task lifecycle summary không chứa đủ dependencies; chỉ thêm cạnh từ task-update thành công khi parser biết schema. Hook báo gọi tool chưa chứng minh tool thành công. [Hooks](https://code.claude.com/docs/en/hooks), [Tools](https://code.claude.com/docs/en/tools-reference)
4. `--include-hook-events` dùng chẩn đoán hook, không thay thế payload semantic. Khi bật forwarding subagent text, lọc thinking và nội dung nhạy cảm trước khi lưu.
5. Runner hiện chỉ cho `Read,Edit,Write,Glob,Grep,Bash`. Muốn delegated work map phải cấp rõ `Agent` và task tools trong capability policy; cài observer không tự làm chúng xuất hiện.
6. Đóng pending activities theo kết quả/exit/timeout/cancel do adapter sở hữu. Không dựa duy nhất vào Stop hook; không biến mất telemetry thành lỗi thực thi nếu có outcome độc lập, nhưng phải gắn cờ trace không đầy đủ.

Hooks nên là observer ngắn, không can thiệp permissions/gates hiện có. Mất kênh telemetry đánh dấu coverage; riêng evidence bắt buộc cho gate thì thiếu evidence phải làm gate chưa đạt.

## UI đề xuất

- Task detail có **Quy trình** và **Hoạt động**. Quy trình giữ layout ổn định, hiển thị bước/gates bắt buộc.
- Mở một node thấy scope con, executor, các đầu việc đã phát hiện và lý do thay kế hoạch. Breadcrumb giữ Task → bước → scope → work item.
- Hoạt động có tree/timeline; có thể hiện dependencies đã khai báo trên work map. Tooltip/link chỉ ra nguồn của mỗi cạnh.
- Cạnh `contains`/`spawned_by` khác `depends_on`. Các cạnh suy luận chỉ xuất hiện khi người dùng bật, nét đứt và không ảnh hưởng trạng thái.
- Với scope động, hiển thị “3 việc xong, 2 đang làm, tiếp tục khám phá”; không tạo phần trăm dựa trên số bước chưa biết.
- Người dùng luôn mở được evidence/attempt/trace từ node. Partial coverage, resumed session và unknown effects có trạng thái riêng.

Đây là đặc tả UI, chưa sửa giao diện ứng dụng hoặc mock RushDino trên Claude Design.

## Thứ tự triển khai

| Đợt | Thay đổi cụ thể | Điều kiện xong |
| --- | --- | --- |
| 1 | Event contract/sink qua `CodingAgentTask`; sửa Claude parser; child spans và attempt→trace links | Fake CLI chứng minh tool/result/parent IDs và closure; xem được timeline bên trong một run |
| 2 | Hook config theo run, semantic work-item relations; Pi adapter + observer | Hai adapter cho cùng projection, giữ source/capability coverage; không chỉnh global config |
| 3 | Fixed mode thực sự, node `coding_agent`/`subworkflow`, parent-child admission/lifecycle | Một template cố định chạy Pi/Claude ở bước triển khai, giữ nguyên các bước kiểm chứng/bàn giao |
| 4 | Tổng quát Task/phase controller thành adaptive scope controller dùng cùng scheduler | Task mơ hồ lập thêm nhóm việc từ kết quả; scope này lồng được trong bước cố định |
| 5 | Work map drill-down, revision history và gate evidence; tối ưu planner/tool loadout | Người dùng nhìn rõ kế hoạch bắt buộc, việc phát sinh và kết quả thực tế |

Ưu tiên observability trước để tránh xây UI trên activity strings đã mất dữ liệu. Có thể giao bản hữu ích ở đợt 3: fixed workflow + autonomy của coding agent + tracking. Không cần chờ native adaptive planning hoàn chỉnh.

## Migration và kiểm chứng cần có

- Schema mới qua forward migration; giữ v2/v3 và legacy template/revise semantics. Chế độ fixed mới phải explicit, không retroactively khóa run cũ.
- Parent-child identity, budget/authority, lifecycle và output binding nằm trong durable state; trace IDs không trở thành khóa quyền hạn.
- Kiểm tra fixed topology không bị child thay đổi; output sai schema hoặc thiếu gate evidence không mở bước sau.
- Task khám phá với mock results khác nhau tạo số nhóm việc khác nhau, giữ kết quả nhóm cũ, không replay side effects.
- Một outer node có Pi/Claude subagents song song hiển thị đúng containment; không thêm dependency theo thời gian đến.
- Duplicate/out-of-order events, reconnect/resume và agent ID tái sử dụng không tạo trùng hoặc nối sai scope.
- Cancel/restart/timeout thu hồi cây process và child scopes; outcome chưa biết không retry tự động. Late events chỉ bổ sung evidence, không hồi sinh một attempt terminal.
- Budget gốc ràng buộc mọi children; reserve/settle một lần ở leaf, rollup không double-count; child đang chờ không giữ worker slot gây deadlock.
- Managed hook policy chặn observer, unsupported CLI version, thiếu task tool hoặc event bị cắt đều hiện mức coverage đúng.
- Native work-map và external task relations là dữ liệu khai báo, không thay thế bằng chứng build/test/verification.

Các checks trên là acceptance criteria cho implementation tương lai. Nghiên cứu này chưa cài hooks hay triển khai node capabilities mới.

### Kiểm tra đã thực hiện cho báo cáo

Đã kiểm tra các liên kết file nội bộ, code fences và whitespace của hai tài liệu mới. Đã đối chiếu version/help của Claude CLI, chưa gọi model. `cargo check --workspace` và Clippy bị lỗi quyền `sccache`; `cargo test --workspace` tới bước biên dịch server rồi gặp các method chưa tồn tại (`route_task`, `advance_child`, `cancel_task_child`) trong `task_dispatch.rs` đang được phát triển song song. Không coi đây là lỗi do tài liệu hoặc bằng chứng cho runtime đề xuất; không sửa source của công việc khác. Thay đổi của nghiên cứu chỉ là tài liệu, nên không có dịch vụ bị ảnh hưởng cần rebuild/restart.
