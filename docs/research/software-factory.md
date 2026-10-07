# RushDino theo hướng software factory

Ngày nghiên cứu: 2026-10-07. Đây là đề xuất để thảo luận, chưa phải ADR hay cam kết triển khai. Phạm vi: AI software factory cho phát triển phần mềm; đồng thời dùng RushDino làm repo thử nghiệm đầu tiên.

## Kết luận đề xuất

Phát triển RushDino thành nơi điều hành việc giao phần mềm từ yêu cầu đến bản thay đổi có bằng chứng kiểm chứng. Giữ Main, Project PM và runtime hiện tại; bổ sung một luồng software delivery trong Project. Coding agent là executor có thể thay thế, còn RushDino sở hữu hợp đồng công việc, tiến độ bền vững, quyền thực thi, kiểm chứng và quyết định bàn giao.

Sản phẩm đầu tiên nên nhận một bug có cách tái hiện, tạo patch trong workspace riêng, chạy kiểm chứng độc lập và trả một gói bàn giao để người dùng duyệt. Chưa cần tự động phát hành hoặc tự viết lại toàn bộ RushDino.

## Nghiên cứu: những gì đáng học

| Nguồn gốc | Điều nguồn mô tả | Bài học áp dụng đề xuất |
| --- | --- | --- |
| [StrongDM Software Factory](https://factory.strongdm.ai/) | Specs và scenarios điều khiển agent viết code, chạy harness và hội tụ; dùng scenarios tách khỏi code triển khai và các bản mô phỏng dịch vụ bên ngoài | Tách tiêu chí nghiệm thu khỏi quyền sửa của agent triển khai. Chỉ mô phỏng các dependency cần cho bài toán cụ thể |
| [OpenAI Harness Engineering](https://openai.com/index/harness-engineering/) | Kinh nghiệm xây phần mềm bằng agent, tập trung môi trường, tài liệu truy cập được, feedback và ràng buộc kiến trúc bằng công cụ | Đầu tư repo dễ chạy, dễ quan sát, dễ kiểm chứng trước khi tăng số agent |
| [Anthropic: Effective harnesses for long-running agents](https://www.anthropic.com/engineering/effective-harnesses-for-long-running-agents) | Initializer chuẩn bị môi trường; coding agent tiến từng phần và để lại artifacts cho phiên sau; compaction đơn thuần chưa đủ | Mỗi lượt có mục tiêu nhỏ, checkpoint, trạng thái kiểm chứng và cách chạy lại rõ ràng |
| [OpenAI Symphony](https://github.com/openai/symphony) | Orchestration biến công việc thành các lượt triển khai cô lập; demo cung cấp bằng chứng CI/review và bàn giao PR. README gọi đây là engineering preview cho môi trường tin cậy | Học hợp đồng giữa công việc và executor, cùng cách thu bằng chứng; không cần đưa thêm scheduler thứ hai vào RushDino |

Đây là nguồn trực tiếp nhưng chủ yếu là báo cáo của bên xây dựng, không phải nghiên cứu so sánh độc lập. Các kết quả tốc độ hoặc mô hình “không cần người review code” không chứng minh RushDino sẽ đạt cùng kết quả. Báo cáo này không lấy số token tiêu thụ, số dòng code hay số agent làm chỉ số thành công.

Định nghĩa làm việc của bản đề xuất: software factory là một quy trình lặp lại được, chuyển yêu cầu có tiêu chí thành phần mềm đã được kiểm chứng, có truy vết và có chính sách bàn giao. Tự động viết code chỉ là một công đoạn.

Tham khảo sâu hơn: [Attractor của StrongDM](https://github.com/strongdm/attractor) công bố các đặc tả để triển khai pipeline agent; không nên nhầm repo đặc tả với một implementation đã được kiểm chứng đầy đủ. [Symphony SPEC](https://github.com/openai/symphony/blob/main/SPEC.md) hữu ích cho workspace, reconciliation và retry, nhưng không bắt buộc một chính sách sandbox chung hoặc khôi phục chính xác toàn bộ scheduler sau restart. RushDino nên giữ các bảo đảm durable runtime của mình khi học từ những thiết kế này.

## Hiện trạng RushDino

Phân biệt thông tin từ tài liệu kiến trúc với phần đã đối chiếu trực tiếp trong source. Không thực hiện audit toàn bộ hệ thống.

| Nền tảng | Bằng chứng trong repo | Khoảng trống cho factory |
| --- | --- | --- |
| Main và Project PM, inbox theo Project | [ARCHITECTURE.md](../../ARCHITECTURE.md), phần Runtime and Orchestration | Cần hợp đồng giao phần mềm rõ hơn một prompt hội thoại |
| Specs có revision được duyệt và criteria | [ARCHITECTURE.md](../../ARCHITECTURE.md), phần Library and Specs | Cần nối criterion với scenario và kết quả thực thi trên đúng bản code |
| Workflow có attempt, budget, recovery | [Dispatcher](../../crates/server/src/orchestration/workflow_dispatch.rs) và kiến trúc | Workflow hiện chưa thực thi code |
| Node Workflow gọi provider không có tools | [engine_workflow_nodes.rs](../../crates/agent/src/engine_workflow_nodes.rs): `tools: None`, từ chối tool calls | Verifier kiểm tra nội dung không thay thế build/test/runtime evidence |
| Tool coding agent dùng Claude Code | [coding_agent.rs](../../crates/agent/src/tools/coding_agent.rs), [executor](../../crates/server/src/coding_agents/claude_code.rs) | Có cwd, resume session, timeout và process group; chưa phải giao thức hoàn chỉnh giữa Workflow, patch, commit và kiểm chứng |
| Playbook, Stage, Gate | [ADR 0002](../adr/0002-workflows-are-dynamic-playbooks-are-constraints.md), kiến trúc ghi là planned | Cần gate được runtime thực thi; không chỉ có lời nhắc trong prompt |
| Function nodes | [ADR 0012](../adr/0012-workflow-function-nodes.md), trạng thái proposed | Phạm vi đề xuất là Library, không có shell/network; không thể coi ADR này đã cho phép coding execution |
| Trials và Learning | [ARCHITECTURE.md](../../ARCHITECTURE.md), phần Experiments/System learning | Trials hiện chặn `coding_agent`; có thể học cách lưu phiên bản và evidence nhưng không dùng nguyên trạng làm factory runner |
| Sandbox và kill switch | [ARCHITECTURE.md](../../ARCHITECTURE.md), [tech debt](../tech-debt.md) | Fence hiện còn đọc ngoài workspace và truy cập mạng; unattended execution cần hợp đồng quyền phù hợp hơn |

`CONTEXT.md` được project instructions tham chiếu nhưng không có trong checkout khi nghiên cứu. Các thay đổi web đang có sẵn trong working tree không thuộc nghiên cứu này.

## Ba hướng sản phẩm

1. **Bảng điều khiển coding agents.** Dễ bắt đầu, nhưng giá trị chủ yếu là giao việc và xem log; chưa giải quyết chất lượng bàn giao.
2. **Software delivery trong Project — hướng khuyến nghị.** Nhận một thay đổi cụ thể, ràng buộc scope, triển khai trong workspace riêng, kiểm chứng và bàn giao patch/PR. Tận dụng phần lớn runtime sẵn có.
3. **Factory tự phát triển sản phẩm liên tục.** Nhận mục tiêu lớn, tự chia backlog và tự merge/release. Chỉ nên thử sau khi có dữ liệu về chất lượng và khả năng phục hồi của hướng 2.

Giả thuyết định vị: RushDino giúp một cá nhân hoặc nhóm nhỏ quản lý kết quả phát triển phần mềm qua nhiều dự án, với trạng thái và bằng chứng nằm trong tay họ. Đây là giả thuyết sản phẩm cần kiểm chứng, không phải kết luận đã khảo sát thị trường.

## Luồng mục tiêu

```text
Yêu cầu → Spec + scenarios → PM lập kế hoạch
                              ↓
                 Workspace riêng tại base commit
                              ↓
                 Coding executor → candidate commit
                              ↓
                   Kiểm chứng độc lập
                     ↙              ↘
             Lỗi + evidence       Đạt các gates
                   ↓                  ↓
          Sửa trong giới hạn     Patch/PR + evidence
                                      ↓
                          Duyệt bàn giao → tích hợp
```

Main vẫn là nơi người dùng giao việc. PM sở hữu kế hoạch và phạm vi. Workflow sở hữu trạng thái; executor sở hữu thực thi và dừng child process; verifier tạo kết quả kiểm chứng; runtime quyết định gate bằng dữ liệu đã ghi nhận. Không để agent tự tuyên bố hoàn thành là điều kiện đủ để qua gate.

### Hợp đồng tối thiểu cần bổ sung

Đây là các trường dữ liệu đề xuất, chưa yêu cầu tạo từng bảng/entity riêng:

- **Đầu vào bất biến:** Project, Spec revision, repo, base commit, scope, budget và policy version.
- **Thực thi:** workspace, attempt id, executor/session, deadline, heartbeat và kết quả kết thúc.
- **Candidate:** commit hoặc digest của toàn bộ snapshot, diff và artifacts. Kiểm chứng phải chạy trên snapshot này.
- **Evidence:** scenario/check version, candidate digest, môi trường, lệnh, exit code, log/artifact digest và thời điểm.
- **Bàn giao:** candidate đã được kiểm chứng, kết quả gates và thẩm quyền tích hợp. Candidate thay đổi phải kiểm chứng lại; target branch thay đổi cần kiểm tra lại trên bản tích hợp.

Mở rộng Workflow bằng capability có hợp đồng thực thi và quyền riêng, qua ADR/schema review. Giữ node tạo nội dung hiện tại. Tái sử dụng broker/supervisor và coding adapter sau khi kiểm tra lifecycle; không bọc tùy tiện shell vào function node của ADR 0012. MVP dùng một executor đang có; thêm executor khác khi có nhu cầu đo được.

### Kiểm chứng độc lập phải có ý nghĩa

Agent triển khai được biết hành vi yêu cầu và được viết test của mình. Bộ nghiệm thu dùng để quyết định bàn giao phải được phiên bản hóa và bảo vệ khỏi agent sửa. Một phần tình huống biến thể có thể được giữ riêng để đánh giá; không giấu yêu cầu sản phẩm cần thiết.

Runner kiểm chứng dựng môi trường từ candidate đã khóa. Test phải chứng minh thất bại trên bản lỗi và thành công trên bản sửa khi phù hợp. Exit code và assertions quyết định điều kiện xác định; model chỉ hỗ trợ đánh giá những yếu tố định tính như tính rõ ràng hoặc UX, với lý do và evidence. Một agent thứ hai đọc cùng lời kể không tạo ra kiểm chứng độc lập.

Worktree tách các chỉnh sửa Git nhưng không phải ranh giới bảo mật. Nếu executor vẫn đọc được home hoặc truy cập mạng, scenarios riêng và credentials có thể chưa được cô lập. Trước khi chạy unattended, cần policy đọc/ghi/network, credentials theo task và enforcement bên ngoài agent; lựa chọn sandbox/VM phải phù hợp cả toolchain macOS.

### Phục hồi và giới hạn vòng sửa

Runtime restart không đồng nghĩa được chạy lại tác vụ có tác dụng phụ. Phải đối chiếu process/session, checkpoint và candidate; giữ `unknown` khi không xác định được. Giới hạn số lần sửa, thời gian và chi phí là điều kiện dừng thực tế, kể cả khi executor không báo đầy đủ token usage. Không coi usage thiếu là chi phí bằng không.

Thử nghiệm ban đầu dùng tối đa hai lượt sửa sau lượt triển khai đầu. Lỗi môi trường, spec thiếu và patch sai được báo khác nhau để tránh lặp model vô ích. Tích hợp được serialize trên mỗi target branch, dù triển khai có thể song song ở các workspace khác nhau.

## MVP: một dây chuyền sửa bug

Chọn 10–20 bug nhỏ có khả năng tái hiện trong repo tin cậy; ưu tiên thay đổi dễ chạy kiểm chứng. Chưa dùng auth, migrations hay release infrastructure làm nhóm thử đầu tiên. Chốt tiêu chí trước khi chạy; lưu cả những trường hợp thất bại.

1. **Lập baseline:** chạy quy trình coding agent hiện tại trên nhóm việc tương đương; đo thời gian người can thiệp và kết quả nghiệm thu. Tách nhóm hiệu chỉnh khỏi nhóm đánh giá chưa dùng để chỉnh harness.
2. **Nối một lát cắt hoàn chỉnh:** Spec → workspace → coding executor → runner → evidence bundle → patch bàn giao. Một repo, một executor, một lượt đang chạy là đủ cho lần đầu.
3. **Kiểm tra độ bền:** dừng/hủy, timeout, crash giữa chừng, thiếu usage, test thất bại, candidate thay đổi và merge conflict. Bằng chứng cũ không được dùng để duyệt code mới.
4. **Mở rộng theo số liệu:** thêm stage/gate enforcement, nhiều workspace và adapter khi bước trước cho thấy lợi ích. Tự động merge chỉ cho nhóm thay đổi đủ điều kiện và được người dùng bật chính sách rõ ràng.

Điều kiện đầu ra MVP: patch có thể áp dụng, mapping criterion → evidence, lệnh chạy lại, phiên bản môi trường, chi phí/thời gian đã biết cùng phần chưa biết, và trạng thái bàn giao rõ ràng. Không cần xây thêm dashboard lớn để chứng minh giá trị.

Các chỉ số chính: tỷ lệ thay đổi được nghiệm thu độc lập; số phút người can thiệp trên mỗi thay đổi; tổng chi phí trên mỗi thay đổi được nghiệm thu; thời gian từ yêu cầu đến candidate đạt; lỗi phát hiện sau nghiệm thu trong một cửa sổ quan sát cố định. Báo cả số mẫu và độ khó công việc; 10–20 mẫu chỉ giúp chọn hướng, chưa chứng minh độ tin cậy production.

Mốc quyết định đề xuất: so với baseline, giảm thời gian can thiệp mà không giảm tỷ lệ nghiệm thu hoặc tăng lỗi lọt; đồng thời toàn bộ bài kiểm tra về hủy, phục hồi và gắn evidence đúng candidate phải đạt. Ngưỡng thương mại về giá và thời gian cần do chủ sản phẩm đặt sau khi có baseline.

## Những ý tưởng để phát triển tiếp

- **Nghiệm thu bằng hành vi:** người dùng mô tả hoặc ghi lại một flow; PM chuyển thành scenario để người dùng chỉnh, runner tái hiện và đính kèm evidence.
- **Chế độ rehearsal:** chạy bug/tính năng trên snapshot và test services trước khi mở PR; phù hợp với việc thử thay đổi trong RushDino.
- **Học từ thất bại:** Learning đề xuất cải thiện instruction hoặc scenario từ run lỗi; Trials đánh giá trước khi áp dụng. Không tự sửa bộ chấm để làm kết quả trông tốt hơn.
- **Chi phí có trần:** PM chọn kế hoạch phù hợp ngân sách, dừng với phần việc đã làm và lý do cụ thể khi vượt trần.
- **Mô phỏng dependency có chọn lọc:** bắt đầu từ một dependency thường làm test chậm hoặc thiếu ổn định; giữ một tập kiểm tra đối chiếu dịch vụ thật để phát hiện mô phỏng lệch thực tế.

Thứ tự ưu tiên: tính đúng của bàn giao → độ bền của thực thi → giảm thao tác người dùng → tăng throughput. Lợi thế cần xây là sự tin cậy vào kết quả mỗi công việc.

## Kiểm tra trong phiên nghiên cứu

Đã đối chiếu tài liệu với đường chạy Workflow và adapter Claude Code, và đọc nguồn web trực tiếp. Chỉ thêm tài liệu này; chưa thay source hoặc triển khai factory.

Đã thử ba lệnh bắt buộc của repo: `cargo check --workspace`, `cargo clippy --workspace -- -D warnings`, `cargo test --workspace`. Cả ba dừng trước biên dịch vì `sccache: Operation not permitted (os error 1)` trong sandbox. Không có kết quả test pass được xác nhận trong phiên này.
