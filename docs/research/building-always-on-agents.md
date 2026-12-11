# Agent tiếp tục công việc qua nhiều lượt chạy như thế nào?

William Hu mô tả một agent có thể nhận việc, chờ hàng giờ rồi quay lại đúng cuộc hội thoại. Trong khoảng chờ, hệ thống giữ sự kiện, thời hạn và tiến độ. Mô hình chỉ cần chạy ở những thời điểm có việc để xử lý. Một *run* là một lượt làm việc. Một *session* giữ lịch sử trao đổi và gọi công cụ, có thể trải qua nhiều lượt. [William Hu, *Building always-on agents*, Anthropic, 13/11/2026](https://claude.com/resources/articles/building-always-on-agents) · [Kiến trúc session của Anthropic](https://www.anthropic.com/research/managed-agents)

## Một lời hẹn đi qua hệ thống như thế nào?

Giả sử người dùng nói “Nếu sau hai giờ ticket này vẫn chưa có người nhận thì báo mình”. Agent cần giữ mã ticket, thời hạn, điều kiện báo và nơi trả lời. Khi đến hạn, nó đọc trạng thái hiện tại từ hệ thống ticket. Nếu đã có người nhận, lời hẹn kết thúc trong im lặng. Đây là ví dụ minh họa cho năm thành phần trong bài. [Thiết kế của William Hu](https://claude.com/resources/articles/building-always-on-agents)

| Thành phần | Vai trò trong ví dụ |
| --- | --- |
| Event inbox | Ghi yêu cầu trước khi xác nhận đã nhận. Worker đọc các sự kiện đang chờ. Nếu người dùng sửa lời hẹn ngay sau đó, hai tin có thể được xử lý cùng một lượt. |
| Timers | Lưu thời hạn hai giờ và đưa một sự kiện vào inbox khi đến hạn. Một lần hẹn có điểm kết thúc. Lịch định kỳ còn phải tính lần chạy tiếp theo. |
| Memory | Giữ điều kiện người dùng đặt và mã ticket. Mỗi lần thức dậy, agent có thể tra lại người phụ trách ở hệ thống quản lý ticket. |
| Permissions | Hệ thống kiểm tra quyền đọc ticket và quyền gửi. Nếu một thao tác cần duyệt, nó lưu lời gọi đang chờ. Worker có thể xử lý việc khác cho đến khi câu trả lời đánh thức đúng session. |
| Outbox | Nếu điều kiện vẫn đúng, ghi thông báo chờ gửi. Dispatcher có thể điều tiết và thử gửi lại theo chính sách. Với ứng dụng đơn giản, tác giả cũng chấp nhận gọi công cụ gửi trực tiếp. |

Một lựa chọn quan trọng là khi nào làm phiền người dùng. Với ví dụ trên, bộ đánh giá cần có cả ticket còn bỏ trống lúc hết hạn và ticket vừa được nhận trước hạn. Đo số lần bỏ sót ở nhóm đầu, số thông báo thừa ở nhóm sau và số tin gửi trùng khi sự kiện đến hai lần. Đây là cách cụ thể để kiểm tra quyết định gửi hoặc im lặng. [Nguyên tắc đánh giá trong phần Outbox](https://claude.com/resources/articles/building-always-on-agents)

## Nếu tiến trình dừng ngay sau khi gửi

Giả sử phía nhận đã đăng thông báo nhưng worker dừng trước khi ghi nhận thành công. Khi khởi động lại, inbox vẫn cho biết còn việc dang dở. Gửi lại có thể tạo thông báo thứ hai. Nếu API đích hỗ trợ *idempotency key*, có thể dùng lại cùng một mã cho các lần thử của cùng một hành động. Nếu chỉ đọc được lịch sử giao nhận, có thể đối soát trước khi thử lại. Khi cả hai cách đều không khả dụng, sản phẩm phải quyết định giữa rủi ro gửi trùng và bỏ sót. [AWS Builders’ Library về retry và idempotency](https://aws.amazon.com/builders-library/making-retries-safe-with-idempotent-APIs/)

## Phần nào Claude Managed Agents cung cấp?

Với Messages API hoặc Agent SDK, ứng dụng sở hữu hạ tầng điều phối. Với Managed Agents ở giai đoạn beta, Anthropic cung cấp session, kho memory có phiên bản, chính sách quyền cho công cụ chạy phía dịch vụ và lịch định kỳ có thể mở session trực tiếp. Trong kiến trúc của bài, ứng dụng vẫn phụ trách inbox, các lời hẹn một lần và outbox nếu cần. Với custom tool do ứng dụng thực thi, ứng dụng cũng chịu trách nhiệm kiểm tra quyền. [Bài gốc](https://claude.com/resources/articles/building-always-on-agents) · [Memory](https://platform.claude.com/docs/en/managed-agents/memory) · [Permission policies](https://platform.claude.com/docs/en/managed-agents/permission-policies) · [Scheduled deployments](https://platform.claude.com/docs/en/managed-agents/scheduled-deployments)

## Đối chiếu với RushDino

Đã đọc mã và đặc tả tại `1201d3849` ngày 06/12/2026. Phần này ghi nhận thiết kế và đường thực thi trong checkout.

- **Đánh thức đúng bot.** Trigger có thể đưa sự kiện vào inbox của bot đích. Routine đến hạn cũng đi vào inbox. Công việc được xếp hàng theo bot và cuộc hội thoại gốc, nên các cuộc hội thoại riêng có thể tiến hành song song. [Event triggers](../../crates/agent/src/event_triggers.rs) · [Routine dispatcher](../../crates/agent/src/agent_loops/dispatch.rs) · [Quy tắc inbox](../features/team.md#sleep-wake-and-event-triggers)
- **Giữ ngữ cảnh và hạn chế tin thừa.** RushDino lưu Memory, chỉ dẫn được ghim và nhật ký công việc theo phạm vi trong SQLite. Routine có tùy chọn `quiet_if_empty` để bỏ thông báo khi kết quả rỗng hoặc bot trả `[NO_UPDATE]`. [Memory](../features/memory.md) · [Recurring loops](../features/team.md) · [Xử lý kết quả của routine](../../crates/agent/src/inbox_dispatcher/turn.rs)
- **Phục hồi khi gửi dở.** Khi server khởi động lại, một tin inbox còn ở trạng thái `processing` được đánh dấu thất bại. Với việc của bot đồng đội đủ điều kiện, Main nhận thông tin để kiểm tra phần đã làm. Tương tự, outbox của kênh đánh dấu lỗi nếu lần gửi bị ngắt ở trạng thái `sending`. Lựa chọn này giảm nguy cơ gửi trùng và để lại trường hợp người dùng có thể chưa nhận được tin. [Khôi phục inbox](../../crates/agent/src/agent_message_store/queries.rs) · [Khôi phục outbox](../../crates/server/src/channels/outbox.rs)
- **Khoảng trống cụ thể.** Bộ lập lịch của `routines` có hai kiểu là `Interval` và `Cron`. Nếu muốn thử ý tưởng từ bài, một phạm vi nhỏ là lời hẹn một lần gắn với cuộc hội thoại và một điều kiện cần kiểm tra lại. Tiêu chí thử gồm giữ được lời hẹn qua restart, đánh thức đúng hội thoại và im lặng nếu điều kiện đã hết hiệu lực. Đây là đề xuất thiết kế. [Các kiểu lịch hiện tại](../../crates/agent/src/agent_loops/schedule.rs) · [Công cụ routines](../../crates/agent/src/tools/routines.rs)
