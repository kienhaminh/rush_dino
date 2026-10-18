# Software Factory templates

Đã lưu trong project **RushDino** ngày 2026-10-14: Intake **v1**, Delivery **v2**. File Delivery trong repo đã đổi sang chạy trong runnable environment (2026-10-18) và chưa được lưu lên instance; lưu nó với `expectedVersion: 2` để thành v3. Intake cho tính năng Tasks/Kanban đã chạy ba agent; verifier cuối bị từ chối do trích dẫn không khớp nguyên văn. Phạm vi Delivery dựa trên xác nhận trực tiếp của người dùng và kết quả khảo sát đã lưu. Chưa có PR từ lần chạy này.

| Template | Các bước | Input |
| --- | --- | --- |
| Software Factory · 01 Intake & Scope | Rex triage → Stego khảo sát → Bronto scope | Yêu cầu `signal`, nguồn `source` |
| Software Factory · 02 Build to Draft PR | Tạo environment → triển khai → kiểm thử + review → sửa một lượt → kiểm thử + review lại + probe preview → draft PR → release environment | Phạm vi đã duyệt, tiêu chí, ngoài phạm vi, xác nhận duyệt, tham chiếu yêu cầu |

```mermaid
flowchart LR
  subgraph Intake[01 Intake & Scope]
    A[Rex: triage] --> B[Stego: khảo sát] --> C[Bronto: scope]
  end
  C -. Người dùng duyệt và chạy template 02 .-> D
  subgraph Delivery[02 Build to Draft PR]
    D[environment.create] --> E[Triển khai]
    E --> F[Kiểm thử]
    E --> G[Review]
    F --> H[Sửa một lượt]
    G --> H
    H --> I[Kiểm thử lại]
    H --> J[Review lại]
    H --> P[environment.probe]
    I --> K[Draft PR]
    J --> K
    P --> K
    K --> R[environment.release]
  end
  R --> L[Người dùng duyệt merge]
```

## Cách sử dụng

1. Chạy **01 Intake & Scope** với yêu cầu thực tế. Đọc scope, tiêu chí nghiệm thu và câu hỏi ở đầu ra Bronto.
2. Giải quyết câu hỏi và duyệt phạm vi. Output `delivery_input` của intake luôn đặt `scope_approved: false`; chỉ đổi thành `true` khi người dùng đã duyệt.
3. Chạy **02 Build to Draft PR** với input đã duyệt, gắn với project RushDino. Node đầu là hàm `environment.create`: runtime tạo worktree và nhánh riêng từ `base_branch`, chạy `.rushdino/environment.toml` của repo; mọi agent session làm việc trong worktree đó (theo environment ID) chứ không tự `git worktree add`. Run tạo draft PR vào `base_branch`, rồi `environment.release` dừng service và giữ worktree 72 giờ để người duyệt merge còn chạy thử.

UI hiện chỉ có trình chọn template trong chi tiết một workflow cùng project. Project RushDino đã có intake run để mở trình chọn đó. Có thể gọi API qua local gateway khi đã có yêu cầu cần chạy:

```http
POST http://127.0.0.1:3000/api/workflow-templates/commands
Content-Type: application/json
Origin: http://127.0.0.1:3000
```

```json
{
  "action": "template_run",
  "projectId": "proj_e3c387bff397442c",
  "commandId": "<UUID mới cho yêu cầu chạy>",
  "templateId": "wftpl_5b0928560dc64ea19fd5fe4f2c02c7f9",
  "version": 1,
  "input": {
    "signal": "<Mô tả yêu cầu thực tế, ít nhất 10 ký tự>",
    "source": "manual"
  }
}
```

`template_run` **khởi chạy ngay**, không chỉ tạo bản nháp. Để chạy delivery, dùng ID trong [installed.json](installed.json) và input:

```json
{
  "approved_scope": "<Phạm vi đã được người dùng duyệt>",
  "acceptance_criteria": ["<Kết quả quan sát được để nghiệm thu>"],
  "out_of_scope": [],
  "scope_approved": true,
  "request_reference": "<Intake workflow ID hoặc nguồn yêu cầu>",
  "base_branch": "dev"
}
```

## Hợp đồng và giới hạn

- DAG có ba node intake; delivery có mười node: bảy agent session và ba hàm `environment.*` (create, probe, release). Tối đa hai node đồng thời. Mỗi node một attempt; một lượt sửa rồi kiểm chứng lại. Không có watcher, rẽ nhánh hay vòng lặp tự động.
- Ankylo cần `read`, `write`, `edit`, `bash`, `glob`, `grep`; Triceratops cần đọc repo và `bash`. Preflight (đầu node triển khai) kiểm tra phạm vi đã duyệt, origin và nhánh nền; draft PR kiểm tra GitHub CLI và đăng nhập. Repo không có `.rushdino/environment.toml` làm `environment.create` thất bại: đó là blocker, không có đường lui về worktree tự tạo. Việc lưu template không chứng minh quyền GitHub hoặc shell sẽ đủ khi chạy.
- Check bắt buộc: `cargo check --workspace`, `cargo clippy --workspace -- -D warnings`, `cargo test --workspace`, cùng checks theo vùng thay đổi. Review đọc diff riêng; không sửa code hoặc chạy build đồng thời với verifier.
- Output cuối của verifier/reviewer phải có `passed: true`; `candidate_sha` được truyền đến publisher. Instructions yêu cầu đối chiếu SHA với HEAD và bằng chứng thực. Đây vẫn là kết quả agent báo cáo, chưa phải gate CI có provenance được runtime cưỡng chế.
- Các giới hạn không merge/deploy, repo cố định, một PR, giữ nguyên checkout chính và xử lý kết quả lệnh không rõ ràng nằm trong instructions. Chưa có policy shell riêng để cưỡng chế chúng. Giữ bước merge thủ công.
- `environment.create` có timeout 2700 giây, đủ cho setup (600) và chờ service sẵn sàng (1800) của RushDino, vì service build web và server trong `run`. Service khởi động ở commit nền nên `preview.stale` thường là `true` khi tới draft PR; PR ghi rõ điều đó. Chưa có hàm khởi động lại environment trong Workflow.
- Timeout từng node nằm trong JSON; deadline và ngân sách toàn run do cấu hình runtime quyết định. Không tự tăng ngân sách hay retry tác dụng phụ.
- Lần chạy Tasks/Kanban dùng `base_branch: feat/workflow-orchestration` theo xác nhận người dùng, phụ thuộc PR #300; không đổi base sang `dev` trước khi PR nền merge.
- Runtime đã gặp giới hạn token cộng dồn của session và giới hạn context của verifier; các regression được tái hiện bằng Workflow E2E. Shell có `timeoutSeconds` tùy chọn 1–3600, mặc định 30 giây. Delivery chưa được xem là thành công cho đến khi có candidate, checks, review và draft PR thật.

## Files

- [01-intake.template.json](01-intake.template.json): payload `template_save` có graph và input schema.
- [02-delivery.template.json](02-delivery.template.json): payload delivery.
- [installed.json](installed.json): ID, version và kết quả đọc lại tại instance này.
- [Thiết kế và phần runtime còn thiếu](../../design/software-factory-workflow.md).

Để cài ở instance khác, thêm `projectId` của instance đó và UUID `commandId` vào payload save. Khi cập nhật template đã tồn tại, đọc version hiện tại và dùng nó làm `expectedVersion`; không ghi đè mù bằng `0`.
