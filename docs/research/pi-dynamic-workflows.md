# Cơ chế dynamic workflow của Pi coding agent

Ngày khảo sát: 2026-10-14. Phạm vi: tài liệu và mã nguồn `main` của Pi; chưa chạy Pi hoặc xác minh một release cụ thể. Repository `badlogic/pi-mono` hiện chuyển tới `earendil-works/pi`. Các liên kết `main` có thể thay đổi; chưa chốt được commit SHA qua môi trường khảo sát.

Pi cung cấp một agent harness có thể mở rộng. README xác định plan mode và subagents là những khả năng người dùng bổ sung, không phải workflow mặc định của CLI. [README](https://github.com/earendil-works/pi)

## Workflow được tạo ở đâu?

Có ba lớp cần phân biệt:

| Lớp | Cách hình thành workflow | Ai điều khiển? |
| --- | --- | --- |
| Chuỗi hành động | Chọn tool tiếp theo sau khi nhận kết quả | LLM trong agent loop |
| Chương trình điều phối | Viết script gọi tools, rẽ nhánh, chạy song song | LLM sinh code; runtime thực thi |
| Quy trình tái sử dụng | Skill, prompt template, extension | Tác giả cấu hình hoặc agent viết file |

Đây là cách phân loại từ các nguồn dưới đây, không phải tên các loại Workflow trong API Pi.

## Vòng lặp và thời điểm thay đổi

`runLoop()` nhận messages, gọi model, thực thi tool calls rồi đưa kết quả trở lại context. Nó tiếp tục khi còn tool calls, steering messages, follow-up messages hoặc yêu cầu continuation. `prepareNextTurn` có thể thay context/model/thinking giữa các lượt. [agent-loop.ts](https://github.com/earendil-works/pi/blob/main/packages/agent/src/agent-loop.ts)

`AgentSession._installAgentNextTurnRefresh()` lấy tập tools hiện tại, chuẩn bị cập nhật prompt/tool declarations và trả snapshot cho lượt kế tiếp. `_installAgentBoundaryHooks()` nối quyết định từ extension `turn_end` vào `finishTurn`. Điều này giải thích vì sao thay đổi runtime có thể tác động ngay trong một run. [agent-session.ts](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/src/core/agent-session.ts)

```mermaid
flowchart LR
  A[Yêu cầu và context] --> B[LLM chọn hành động]
  B --> C[Tool hoặc script điều phối]
  C --> D[Kết quả và state]
  D --> E[Boundary hooks và cập nhật context/tools]
  E --> B
  B --> F[Kết thúc khi không còn việc tiếp nối]
```

## Các điểm mở rộng

- `before_agent_start`: bổ sung hướng dẫn trước run.
- `context`: biến đổi messages cho request.
- `tool_call`: sửa input hoặc chặn thực thi.
- `tool_result`: điều chỉnh kết quả.
- `turn_end`, `agent_before_settle`: có thể yêu cầu continuation có điều kiện.
- `agent_settled`: thông báo đã thực sự yên, không dùng để tiếp tục.

State có thể lưu bằng `appendEntry`; dữ liệu này không tự đi vào context của LLM. Reload thay runtime extension, nên không tiếp tục sử dụng state cũ sau reload. [Extensions](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/extensions.md)

Ví dụ `dynamic-tools.ts` đăng ký tool ở `session_start` và từ command chạy sau đó. Vì thế đăng ký tool bằng extension đang sống khác với sửa file extension rồi `/reload`. [Dynamic tools](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/examples/extensions/dynamic-tools.ts)

`ToolExposure` phân biệt tool được khai báo trực tiếp, chỉ model gọi được, chỉ gọi qua code, deferred và hidden. Việc lựa chọn tool hiển thị cho model không đồng nghĩa tạo một sandbox quyền hệ điều hành. [API types](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/src/core/extensions/types.ts)

## Codemode: workflow dưới dạng code

Trong bản nguồn khảo sát, model có thể sinh JavaScript chạy trong QuickJS và gọi `tools.*`. Script hỗ trợ điều kiện, vòng lặp và promises; chỉ output được xuất ra mới trở lại model. Công cụ khám phá gồm `searchTools()` và `describeTool()`. Script không có Node APIs, filesystem hay network trực tiếp. Tuy nhiên side effects của tools đã chạy không được rollback nếu script thất bại. Đây là giới hạn quan trọng khi thiết kế retry. [Codemode](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/codemode.md)

## Skills và templates

Skill được giới thiệu bằng tên/mô tả/path; model đọc toàn bộ `SKILL.md` khi cần. Đây là hướng dẫn được chọn theo ngữ cảnh, không tự bảo đảm thực thi các bước. Có thể ép tải bằng `/skill:name`. [Skills](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/skills.md)

Prompt template mở rộng một slash command thành văn bản có tham số trước khi gửi vào agent. Nó không thêm executable behavior; phù hợp với lời giao việc tái sử dụng. [Prompt templates](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/prompt-templates.md)

## Hai ví dụ orchestration cụ thể

Plan-mode extension tắt built-in edit/write, chặn bash ngoài allowlist, yêu cầu danh sách `Plan:`, rồi chuyển sang execution khi người dùng chọn. Nó nhận `[DONE:n]` để đánh dấu bước xong. Suy luận: đây là cơ chế theo dõi lời báo hoàn thành của model, chưa phải bằng chứng kiểm thử độc lập. [Plan mode source](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/examples/extensions/plan-mode/index.ts)

Subagent extension hỗ trợ single, parallel và chain. Chain duyệt danh sách đầu vào, thay `{previous}` bằng output bước trước và dừng khi gặp lỗi. Vì vậy danh sách của một chain đã được xác định khi gọi tool; tính thích nghi ở cấp parent có thể đến từ các lần gọi tiếp theo. Context riêng không tự chứng minh filesystem riêng. [Subagent source](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/examples/extensions/subagent/index.ts)

Agent definitions là Markdown chứa name, description, tools/model tùy chọn và system prompt. Ví dụ này tìm lại definitions mỗi lần gọi, nên chỉnh vai trò có thể có hiệu lực giữa session. Parallel nhận tối đa 8 tasks, chạy đồng thời 4. Đây là giới hạn của extension mẫu. [Subagent README](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/examples/extensions/subagent/README.md)

Preset `/implement` giao scout tìm context, planner lập kế hoạch, worker triển khai; template yêu cầu model gọi `subagent` với `chain` và truyền `{previous}`. Cơ chế tạo workflow ở đây đi từ prompt → model tạo arguments → extension chạy chuỗi. [Implement preset](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/examples/extensions/subagent/prompts/implement.md)

## Hàm ý cho RushDino — đề xuất, chưa triển khai

[ADR 0002](../adr/0002-workflows-are-dynamic-playbooks-are-constraints.md) mô tả graph có revision và Stage/Gate constraints. Đây là quyết định kiến trúc; báo cáo này không xác minh mức triển khai hiện tại.

Nên tham khảo Pi ở cách chọn khả năng theo ngữ cảnh và cập nhật quyết định sau kết quả. Với workflow dài hạn, đề xuất để agent sinh **patch có cấu trúc**, server kiểm tra version, dependencies, gates và quyền sửa, rồi scheduler thực thi revision hợp lệ. Dùng script cho tính toán/calls cục bộ; dùng graph bền vững cho ownership, retry và recovery. Không dùng một marker văn bản làm điều kiện duy nhất để vượt quality gate.

Phạm vi bằng chứng không bao gồm toàn bộ `pi-durable` hoặc các package cộng đồng. Không kết luận rằng mọi thành phần trong hệ sinh thái Pi đều thiếu scheduler/DAG.

## Kiểm tra thay đổi tài liệu

Đã đối chiếu các API và ví dụ với nguồn chính thức, kiểm tra whitespace của file. Không chạy Pi. Kiểm tra workspace theo hướng dẫn repo: `cargo check --workspace` đạt; Clippy bị lỗi quyền `sccache` trước khi phân tích; `cargo test --workspace` được dừng chủ động khi còn chạy, nên chưa có kết quả toàn suite. Không thay đổi mã ứng dụng hoặc dịch vụ.
