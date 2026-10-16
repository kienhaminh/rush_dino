# Software Factory — workflow đề xuất

Ngày: 2026-10-14. Trạng thái: đã lưu Intake v1 và Delivery v2 trong project RushDino; đang kiểm chứng workflow thật cho Tasks/Kanban, chưa bật automation. Xem [template và cách sử dụng](../workflows/software-factory/README.md).

Nguồn yêu cầu: sơ đồ “The software factory” người dùng cung cấp. Mục tiêu là chuyển tín hiệu thành thay đổi có kiểm chứng và bàn giao có truy vết. Các tên dịch vụ trong ảnh là ví dụ tích hợp, chưa phải cấu hình được chọn cho RushDino.

## Luồng mục tiêu

```mermaid
flowchart LR
    A[Yêu cầu thủ công / phản hồi UI] --> I[Chuẩn hóa yêu cầu]
    W[Slack / transcript / CI] -. Tích hợp nguồn .-> I
    I --> T{Triage và khử trùng lặp}
    T -->|Thiếu dữ liệu| Q[Câu hỏi cụ thể cho người dùng]
    T -->|Việc lớn| S[Scope + tiêu chí + kế hoạch để duyệt]
    T -->|Việc nhỏ đủ dữ liệu| P[Khóa scope và tiêu chí]
    P --> B[Checkout riêng từ base commit]
    B --> C[Tái hiện → sửa → kiểm thử]
    C --> E[Candidate + logs + ảnh trước/sau]
    E --> R[Review độc lập trên candidate]
    R -->|Có lỗi; còn ngân sách| F[Sửa theo finding]
    F --> E
    R -->|Đạt| PR[PR + bằng chứng]
    R -->|Hết ngân sách / lỗi môi trường| H[Bàn giao blocker]
    PR --> G[Người dùng duyệt merge]
    G -. Tích hợp sau .-> D[Deploy → QA → báo kết quả về nguồn]
```

## Bản template đã tạo

Repo được chọn: `/Users/kien.ha/Code/RushDino`, PR target theo `base_branch` (mặc định `dev`; lần Tasks/Kanban dùng `feat/workflow-orchestration` theo người dùng), dừng ở draft PR để người dùng duyệt merge. Hai template tách điểm duyệt phạm vi:

1. **Software Factory · 01 Intake & Scope**: Rex triage → Stego khảo sát → Bronto đề xuất phạm vi. Chỉ đọc; đầu ra luôn có `scope_approved: false`.
2. **Software Factory · 02 Build to Draft PR**: Ankylo tạo worktree → triển khai → Triceratops kiểm thử và review song song → Ankylo sửa một lượt → Triceratops kiểm thử và review lại → Ankylo tạo draft PR. Input yêu cầu `scope_approved: true` do người dùng quyết định.

Đây là DAG cố định với tối đa hai node đồng thời, mỗi node một attempt, một lượt sửa. Không phải engine có nhánh điều kiện hoặc vòng lặp. Output schema yêu cầu kết quả thành công tại các bước chuẩn bị, tạo candidate và kiểm tra cuối trước publication; kết quả false làm validation thất bại. Schema kiểm tra cấu trúc/kết quả do agent báo cáo, chưa xác minh độc lập exit code hay Git SHA. Giới hạn repo, worktree, quyền push và điểm dừng PR đang nằm trong instructions của template, chưa phải chính sách cưỡng chế ở shell runtime. Watchers, human-gate trong cùng run, retry reconciliation đầy đủ, merge và deploy chưa được triển khai.

Bảng dưới là hợp đồng mục tiêu của factory đầy đủ; các bảo đảm ở mức runtime vẫn cần triển khai và kiểm chứng.

| Bước | Đầu ra cần lưu | Điều kiện tiếp tục |
| --- | --- | --- |
| Intake | Nội dung yêu cầu, liên kết nguồn, repo, tiêu chí, khóa khử trùng lặp | Có nguồn và mục tiêu xác định |
| Triage | small / scope / needs-input; lý do và vùng thay đổi dự kiến | Chỉ small với tiêu chí đủ rõ được triển khai |
| Workspace | Base commit, checkout, branch, quyền và hạn mức | Workspace được runtime xác nhận |
| Reproduce + build | Bằng chứng trước sửa, diff, candidate commit/digest | Có thay đổi nằm trong scope |
| Verify | Candidate digest, lệnh, exit code, log và artifact | Các kiểm tra bắt buộc thành công trên đúng candidate |
| Review | Finding theo file/dòng, mức độ, candidate được review | Không còn finding chặn bàn giao |
| Repair | Candidate mới và finding đã xử lý | Kiểm chứng lại sau mỗi thay đổi; chưa hết hạn mức |
| Handoff | PR hoặc patch, tóm tắt, evidence, giới hạn còn lại | Bàn giao đúng candidate đã được kiểm chứng |

Rex có thể giữ vai trò triage/phạm vi; Ankylo triển khai; Triceratops review; Stego xác minh nguồn; Parasaur viết tóm tắt. Hai template đã đối chiếu tool allowlist của Rex, Stego, Bronto, Ankylo và Triceratops đang có; Parasaur chưa được dùng trong bản đầu. Một reviewer đọc lời kể của implementer không đủ thay thế việc kiểm tra candidate và log thực thi.

## Khả năng hiện tại và phần cần bổ sung

Đối chiếu source ngày 2026-10-14:

- Đã có template version bất biến, input schema, graph v3, ánh xạ JSON giữa node và các node `agent_session` có công cụ. Xem [workflow_templates.rs](../../crates/server/src/orchestration/workflow_templates.rs), [graph.rs](../../crates/common/src/orchestration/graph.rs).
- Graph hiện là DAG; dependency và data mapping chưa có điều kiện thực thi hay vòng lặp review–sửa. Không thể biểu diễn đúng các nhánh trong sơ đồ chỉ bằng nối các node.
- Session node chặn `coding_agent`, `command`, `delegate`, `request_user_input`, `workflow` và các công cụ quản lý lịch. Xem [engine_workflow_sessions.rs](../../crates/agent/src/engine_workflow_sessions.rs). Không giả định node có thể tự mở coding subrun, hỏi người dùng hoặc tạo watcher.
- Verifier hiện đánh giá tiêu chí từ output; factory cần kiểm tra bắt buộc dựa trên exit code và artifact gắn với candidate. Câu “tests passed” trong output của agent không đủ làm gate merge.
- Command tasks đã có snapshot cô lập và diff/integration có provenance trong [workspace/isolate.rs](../../crates/server/src/commands/workspace/isolate.rs) và [workspace/integrate.rs](../../crates/server/src/commands/workspace/integrate.rs). Có thể tái sử dụng qua một cầu nối được runtime quản lý; snapshot này không có metadata Git và session Workflow hiện không được gọi `command`, nên chưa tương đương worktree/PR runner.
- Tài liệu [nghiên cứu software factory](../research/software-factory.md) là đề xuất trước đây; nhận định chỉ có node không dùng tools đã được graph v3 thay đổi, còn các hợp đồng candidate/evidence/gate vẫn cần đối chiếu và triển khai.

## Phần tiếp theo nếu mở rộng thành runtime factory

1. Nối executor được runtime quản lý cho checkout → sửa → kiểm chứng → review → PR, cưỡng chế phạm vi quyền và provenance.
2. Thêm nhánh có điều kiện, giới hạn vòng sửa và chờ quyết định người dùng, cùng kiểm thử cancellation/restart. Không dùng prompt như cơ chế cưỡng chế chặn merge/deploy.
3. Bổ sung watcher từng nguồn với deduplication, watermark, retry và quyền ghi trả về nguồn; chỉ nối merge/deploy/QA khi được cho phép.

## Tiêu chí cần kiểm chứng khi chạy yêu cầu đầu tiên

- Một yêu cầu có thể truy từ nguồn tới run, candidate và PR/patch.
- Yêu cầu thiếu dữ liệu hoặc vượt scope không đi vào bước sửa.
- Sửa trong checkout riêng, bảo toàn thay đổi sẵn có của người dùng.
- Candidate đổi thì evidence cũ không còn đủ điều kiện bàn giao.
- Review có lỗi dẫn tới lượt sửa có giới hạn; hết giới hạn trả blocker.
- Hủy hoặc restart không tự lặp tác dụng phụ chưa xác định kết quả.
- Dừng đúng mức quyền người dùng đã chọn; chưa tự merge, deploy hoặc gửi tin ra kênh ngoài.
