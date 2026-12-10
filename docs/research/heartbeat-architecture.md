# Đề xuất heartbeat cho RushDino

**Quyết định đề xuất.** Heartbeat của Dino (Main) **bật sẵn từ khi server khởi động**, kể cả trước tin nhắn đầu tiên. Runtime cung cấp sẵn prompt và chu kỳ một giờ. Người dùng chỉ cần giao việc bằng lời tự nhiên. Dùng dispatcher, inbox và SQLite của RushDino. Một heartbeat rà nhiều mục tiêu; chỉ những mục tiêu đến lượt và còn quyền xử lý mới làm phát sinh lượt mô hình. Lời hẹn có giờ cụ thể dùng một timer một lần. Dữ liệu mục tiêu, điều kiện hoàn tất và nơi trả lời tồn tại qua các lần khởi động lại.

Đây là thiết kế đề xuất ngày 10/12/2026. Các nhận xét về RushDino dựa trên HEAD `bf208b04b`. Các mặc định một giờ, Main là bot đầu tiên và phạm vi chat riêng là lựa chọn cho lần thử đầu.

**Phạm vi triển khai ngày 11/12.** Main theo dõi người nhận của từng Board task từ chat riêng. Một kỳ rà theo giờ có thể xếp nhiều mục tiêu, mỗi lượt model chỉ thấy một mục tiêu. Quy tắc sản phẩm và bài test qua HTTP mô tả hành vi hiện hành. [Team](../features/team.md#sleep-wake-and-event-triggers) · [Test hẹn giờ qua restart](../../crates/server/tests/it/heartbeat.rs)

## Hành vi lấy từ LangChain

Trong template của LangChain, middleware thiết lập heartbeat theo **người dùng** khi họ nhắn riêng. Lịch mỗi giờ quay lại DM, đọc các mục tiêu đang hoạt động, kiểm tra nguồn thực tế, thực hiện bước tiếp theo trong quyền đã có và chỉ báo khi có tiến triển, hoàn tất hoặc vướng mắc đáng báo. Skill hướng dẫn bỏ qua mục tiêu có `next_check` trong tương lai. Template còn cho phép thỉnh thoảng đề xuất giúp đỡ khi người dùng chưa giao mục tiêu. Với RushDino, lần thử đầu chỉ theo đuổi việc đã được giao để có thể đo chi phí và số lần đánh thức hữu ích. [Heartbeat của mẫu](https://github.com/langchain-samples/Persistent-Agent/blob/3290f69975d09e5cf519f5341ef8748d61036ee0/heartbeat.py) · [Skill mục tiêu](https://github.com/langchain-samples/Persistent-Agent/blob/3290f69975d09e5cf519f5341ef8748d61036ee0/skills/goals/SKILL.md) · [Middleware tạo lịch](https://github.com/langchain-samples/Persistent-Agent/blob/3290f69975d09e5cf519f5341ef8748d61036ee0/middleware/per_user_schedules.py)

Trong cùng mã mẫu, `schedule(in_minutes=120)` tạo lịch `at` với `new_thread=False`; lịch lặp dùng `cron`. Đây là hai cơ chế có thể kiểm tra riêng. Ví dụ, nếu heartbeat chạy đầu giờ, một mục tiêu vừa đủ điều kiện lúc 12:10 có thể được rà lúc 13:00. Lời hẹn cụ thể lúc 12:10 có thể đánh thức agent ngay khi scheduler thấy đến hạn. [Tool lập lịch của mẫu](https://github.com/langchain-samples/Persistent-Agent/blob/3290f69975d09e5cf519f5341ef8748d61036ee0/tools/schedules.py) · [API lịch của LangChain](https://docs.langchain.com/langsmith/python/managed-deep-agents-schedules)

## Chọn cách tích hợp

| Phương án | Khi nào phù hợp | Hệ quả với RushDino |
| --- | --- | --- |
| Dùng một routine kèm prompt rà việc | Thử prompt hoặc demo thủ công | Nhanh, nhưng việc dừng, chống trùng, giới hạn quyền và gom đúng hội thoại phải giải quyết riêng. |
| Tạo một routine cho mỗi mục tiêu | Từng công việc thực sự lặp với nhịp riêng | N mục tiêu cùng giờ có thể tạo N lượt, mỗi mục tiêu còn phải duy trì lịch khi sửa, hoàn tất hay hủy. |
| **Heartbeat chung trong runtime Rust, kèm timer một lần** | Nhiều mục tiêu có thể cùng chờ, kèm một số lời hẹn cụ thể | Tái dùng vòng đánh thức và cơ chế vận hành hiện có. Phần mới tập trung vào trạng thái mục tiêu, chọn việc đến hạn và giao kết quả đúng chat. |
| Tích hợp LangSmith Managed Agents làm runtime thứ hai | Khi tổ chức muốn giao quyền điều phối, lưu thread và chạy agent cho dịch vụ đó | Cần quyết định runtime nào sở hữu lịch, danh tính, lịch sử và việc phục hồi. Lợi ích riêng của heartbeat chưa đủ để RushDino gánh chi phí vận hành và đồng bộ này. |

RushDino phục vụ một operator trên mỗi cài đặt, có thể có nhiều chat, Space và bot. Do đó chỉ cần một nhịp điều phối cho Main trên mỗi cài đặt. **Đơn vị được phép gom trong một lượt LLM là các mục tiêu có cùng hội thoại gốc và phạm vi quyền.** Chat cá nhân và hai Space không dùng chung một prompt chỉ vì cùng thuộc một operator. [Kiến trúc hiện tại](../architecture.md) · [Phạm vi Memory](../features/memory.md)

## Đường đi của một lượt

```mermaid
flowchart TD
    U["Operator giao việc trong chat"] --> G["SQLite: mục tiêu, quyền, hội thoại, mốc thời gian"]
    B["Server khởi động · nạp mặc định hoặc lựa chọn đã lưu"] --> D
    D["Dispatcher hiện tại · nhịp 15 giây"] --> S["Chọn mục tiêu đến hạn"]
    G --> S
    S -->|"Không có việc"| Q["Chờ nhịp sau · 0 lượt LLM"]
    S -->|"Đến phiên rà theo giờ hoặc timer một lần"| I["Ghi lượt kiểm tra và tin inbox cùng giao dịch"]
    I --> W["Worker của Main · lượt heartbeat có phạm vi riêng"]
    W --> R["Đọc nguồn hiện tại · thực hiện bước được giao"]
    R --> T["Ghi bằng chứng, trạng thái, thời điểm lần tới"]
    T -->|"Thay đổi cần báo"| N["Thông báo trong chat gốc hoặc Attention"]
    T -->|"Đang chờ"| Q
```

1. **Nhận việc.** Trong chat riêng có thẩm quyền, Dino nhận “theo dõi ticket #42 đến khi có người nhận” và lưu tiêu chí hoàn tất, nguồn được đọc, hội thoại gốc và tham chiếu tới yêu cầu của operator. Nếu kết quả của việc đã giao chỉ có thể biết sau, Dino tự ghi mục tiêu và chọn lần kiểm tra tiếp theo ngay trong lượt nhận việc. Yêu cầu có giờ cụ thể được ưu tiên. Người dùng không phải tạo routine, soạn prompt, chọn giờ hay xác nhận bật theo dõi. Cùng một lần gọi tool bị retry phải trả về cùng mục tiêu. Operator có thể xem, sửa, tạm dừng hoặc hủy qua chat.
2. **Chọn việc.** Gắn truy vấn mục tiêu đến hạn vào nhịp dispatcher hiện có. Khi phiên rà theo giờ đến hạn, chọn mục tiêu `active` có `next_review_at <= now`. Mốc `wake_at` dành cho lời hẹn cụ thể được xét ở từng nhịp 15 giây. Một mục tiêu đang có lời hẹn tương lai được bỏ qua ở kỳ rà thường. Dùng UTC cho thời điểm lưu trữ, giữ múi giờ khi diễn giải lời người dùng. Nhịp 15 giây là độ phân giải quét khi server hoạt động; thời gian chờ worker và provider cộng thêm vào độ trễ. [Dispatcher](../../crates/agent/src/inbox_dispatcher/mod.rs)
3. **Đánh thức.** Xếp việc vào inbox với nguồn hệ thống và `wake_id` do runtime phát hành. Worker đọc lại mục tiêu, phiên bản, trạng thái và quyền từ SQLite trước khi gọi mô hình. Khi có nhiều mục tiêu, tạo từng lô theo hội thoại và phạm vi quyền. Chọn mục quá hạn lâu nhất trước, giới hạn kích thước lô; công việc chưa nhận vẫn nằm trong hàng chờ để xử lý ở nhịp tiếp theo. [Cách RushDino gắn inbox với hội thoại nguồn](../../crates/agent/src/agent_message_store/mod.rs)
4. **Tiến thêm một bước.** Agent được kiểm tra dữ liệu mới hoặc tiếp tục một hành động nằm trong yêu cầu đã lưu. Nó trả kết quả theo từng mục tiêu: có tiến triển, chờ, cần người dùng hoặc hoàn tất, kèm tham chiếu bằng chứng và thời điểm xem lại nếu còn mở. Một lần gọi công cụ thất bại được ghi thành lỗi kiểm tra. Việc ticket chưa có người nhận là kết quả kiểm tra thành công nhưng mục tiêu còn mở.
5. **Ghi nhận và giao kết quả.** Runtime quyết định tạo thông báo dựa trên chuyển trạng thái và bằng chứng. Dino tự tra dữ liệu và quyền hiện có trước. Chỉ khi thiếu quyết định, thông tin hoặc quyền mà Dino không thể tự lấy và việc đó chặn bước tiếp theo, Dino mới hỏi gộp trong một tin. Nhiều lần kiểm tra cùng phát hiện một blocker chỉ tạo một yêu cầu còn hiệu lực. Nếu operator đã có một câu hỏi đang chờ, tái dùng mục Attention tương ứng. Lượt im lặng vẫn để lại lịch sử, chi phí và lần kiểm tra kế tiếp. [Thông báo gắn với kết quả](../../crates/common/src/user_notifications.rs) · [Attention](../../crates/server/src/attention_service.rs)

**Ví dụ.** Lúc 10:10 operator giao “hai giờ nữa nếu #42 vẫn trống thì báo mình, tiếp tục theo đến khi có người nhận”. Lưu một mục tiêu và một `wake_at` lúc 12:10. Lần rà 11:00 và 12:00 đều bỏ qua mục tiêu này. Khi timer nổ, #42 còn trống thì Dino báo một lần, giữ mục tiêu mở và đặt mốc kiểm tra tiếp theo. Khi nguồn xác nhận đã phân công, lưu biên nhận và hoàn tất. Nếu operator chỉ yêu cầu kiểm tra đúng một lần, điều kiện hoàn tất là *đã kiểm tra và xử lý thông báo theo điều kiện*. Trường hợp đó kết thúc ngay cả khi ticket vẫn trống.

**Ranh giới giữa tool và runtime.** Tool quản lý mục tiêu đề xuất cho phép Dino diễn đạt kết quả cần đạt, tham chiếu ticket, điều kiện báo và thời điểm muốn xem lại. Ví dụ, với #42, runtime chỉ nhận nguồn ticket đã xác thực từ lượt gốc, phép đọc ticket đó và đích trả lời là chat đã giao việc. Định danh chủ sở hữu, tập quyền được thi hành, phiên bản và khóa chống trùng do code gán. Nếu tool đọc ticket không còn quyền hoặc không xác định được phạm vi dữ liệu, lượt nền ghi blocker. Với pilot chỉ đọc, danh mục tool của lượt nền chỉ có truy vấn nguồn được phép và ghi nhận kết quả; shell đa dụng và gọi bot phụ với quyền rộng hơn đều nằm ngoài danh mục này.

## Prompt khi Dino thức dậy

Trong mẫu LangChain, lịch gọi mô hình có một chỉ dẫn riêng mang tên `HEARTBEAT_PROMPT`. Chỉ dẫn dẫn agent tới skill quản lý mục tiêu và dùng `[quiet]` khi không có gì đáng báo. Với RushDino, đề xuất giữ system prompt của Main, rồi gắn chỉ dẫn dưới đây dưới dạng hướng dẫn do runtime sở hữu **chỉ trong lượt heartbeat**. Khi nhịp quét không tìm thấy việc đến hạn, runtime không tạo lượt mô hình. [Prompt trong mã LangChain](https://github.com/langchain-samples/Persistent-Agent/blob/3290f69975d09e5cf519f5341ef8748d61036ee0/heartbeat.py) · [System prompt của RushDino](../../crates/agent/src/system_prompt.rs)

> Đây là lượt kiểm tra nền của Dino. Với từng mục tiêu được giao trong lượt này, đọc điều kiện hoàn tất, điều kiện cần báo và kết quả lần trước. Dùng công cụ được cấp để kiểm tra nguồn hiện tại. Hãy thực hiện bước tiếp theo nếu bước đó thuộc phạm vi đã giao.
>
> Ghi kết quả cho từng mục tiêu, kèm bằng chứng vừa đọc. Nếu nguồn không truy cập được, ghi rõ điều còn chưa biết. Nếu việc còn mở, tự chọn lần kiểm tra tiếp theo dựa trên hạn đã giao hoặc chu kỳ mặc định. Chỉ đề xuất một câu hỏi ngắn khi đã tra nguồn được phép mà bước tiếp theo vẫn cần người dùng. Nếu cùng câu hỏi đang chờ trả lời, tiếp tục chờ.
>
> Nếu người dùng dặn “chỉ báo khi…”, áp dụng đúng điều kiện đó cho thông báo kết quả. Với yêu cầu theo dõi chung, chỉ đề xuất báo khi có tiến triển đáng kể, đã hoàn tất hoặc cần người dùng quyết định. Đối chiếu với lần báo gần nhất để tránh lặp. Khi không có gì đáng báo, ghi kết quả im lặng.

**Dữ liệu theo lượt** được truyền thành bản ghi riêng: lý do thức dậy, giờ hiện tại, ID và phiên bản mục tiêu, yêu cầu gốc, nguồn cần kiểm tra, điều kiện hoàn tất, điều kiện báo, bằng chứng và sự kiện đã báo gần nhất. Nội dung ticket đọc qua tool là dữ liệu từ nguồn. Runtime chọn công cụ, ràng buộc nguồn và đích gửi theo quyền hiện tại. Mô hình trả về kết quả có cấu trúc cho từng mục tiêu; runtime đối chiếu phiên bản và bằng chứng, cập nhật mục tiêu rồi mới phát thông báo nếu đủ điều kiện.

Ví dụ, với yêu cầu “chỉ báo nếu lúc 12:10 ticket #42 vẫn chưa có người nhận”, nếu nguồn lúc 12:10 trả về `assignee_id=17`, Dino ghi đã kiểm tra và đề xuất im lặng. Nếu nguồn trả về `assignee_id=null`, Dino đề xuất báo vì điều kiện đã đúng **dù trạng thái ticket không đổi**. Nếu nguồn bị timeout, Dino ghi lần kiểm tra chưa xác định được kết quả và đề xuất thử lại. Ba ca này kiểm tra được cả chất lượng prompt lẫn quy tắc giao tin.

## Trạng thái tối thiểu và tính nhất quán

Các tên sau mô tả lược đồ đề xuất. SQLite là nguồn sự thật cho vòng đời. Memory và Dreaming có thể giúp agent hiểu sở thích của operator; chỉ thao tác quản lý mục tiêu có thẩm quyền mới được sửa hạn, quyền và trạng thái. Board task hoặc Team room có thể được liên kết như công việc con. Việc một task con được đánh dấu xong cung cấp một bằng chứng cho mục tiêu cha. [Lược đồ routine, inbox và task hiện có](../../crates/common/migrations/20261205090000_initial.sql) · [Quy tắc Team](../features/team.md)

| Bản ghi | Dữ liệu và ràng buộc chính |
| --- | --- |
| Cấu hình heartbeat | Một hàng cho owner Main. Có bật/tắt, chu kỳ và thời điểm rà kế tiếp. Khi khởi động sau cài mới hoặc nâng cấp, runtime tạo hàng mặc định ở trạng thái bật nếu chưa có. Các lần khởi động tiếp theo đọc trạng thái đã lưu, kể cả khi operator đã chủ động tắt. |
| Mục tiêu | ID, khóa tạo theo yêu cầu, bot sở hữu, tham chiếu tới yêu cầu gốc, chat/Space và phạm vi quyền được runtime xác nhận, tiêu chí hoàn tất, trạng thái, bước tiếp, tham chiếu bằng chứng, `next_review_at`, `wake_at` tùy chọn, phiên bản. Trạng thái gồm `active`, `waiting_input`, `paused`, `completed`, `cancelled`. Chờ hệ thống bên ngoài vẫn là `active` kèm mốc xem lại. |
| Lượt kiểm tra mục tiêu | Mỗi hàng nối mục tiêu và phiên bản cần xử lý với lý do đánh thức, thời hạn gốc, tin inbox, run, kết quả và bằng chứng. Các hàng trong một lô dùng cùng tin inbox. Khóa duy nhất `(goal_id, generation)` ngăn heartbeat và timer nhân đôi cùng một lần kiểm tra. Mỗi lần xử lý xong hoặc thay đổi mục tiêu tăng phiên bản và sắp lại mốc kế tiếp. |
| Thông báo | Tái dùng cơ chế ghi ý định gửi cùng kết quả. Khóa chống trùng dựa trên mục tiêu và **sự kiện nghiệp vụ** như lần đầu phát hiện quá hạn hoặc lần gỡ blocker. Khóa cần ổn định qua nhiều lần chạy; mã run hay lời văn do model tạo đều có thể đổi. |

**Khi xếp việc**, dùng một giao dịch SQLite ngắn: chọn lại phiên bản còn hợp lệ, chèn các hàng kiểm tra và tin inbox, tiêu thụ `wake_at` nếu đến hạn, rồi commit. Gọi `Notify` sau commit. Với một phiên rà nhiều lô, chỉ tiến con trỏ kỳ rà sau khi đã lưu bền các lô hoặc một con trỏ tiếp tục phần chưa xếp. Khoá duy nhất ở DB bảo vệ cả hai scheduler chạy chồng. Nếu giao dịch rollback, công việc vẫn đến hạn. Đường routine hiện có ghi tin inbox, lịch sử lần chạy và thời điểm kế tiếp qua nhiều bước riêng; triển khai heartbeat nên tái dùng hàm chèn inbox nhận kết nối giao dịch. [Routine dispatcher](../../crates/agent/src/agent_loops/dispatch.rs) · [Chèn inbox trong giao dịch](../../crates/agent/src/agent_message_store/send.rs)

**Khi kết thúc**, cập nhật theo phiên bản đã nhận bằng compare-and-set, ghi kết quả và ý định thông báo trong cùng giao dịch. Nếu operator hủy, sửa giờ hoặc event đáng tin đã hoàn tất mục tiêu trước đó, kết quả cũ được đánh dấu lỗi thời và không phát thông báo mới. Nếu máy tắt qua nhiều kỳ, khi khởi động lại chỉ cần một lần đánh giá hiện trạng cho mỗi mục tiêu còn hiệu lực. Nếu server do desktop khởi chạy, việc thoát desktop cũng có thể dừng server. Muốn đúng hạn khi máy người dùng đóng, cần một server còn hoạt động. [Vòng đời server](../architecture.md)

**Tín hiệu hoàn tất.** Với nguồn có dữ liệu cấu trúc, runtime kiểm tra tiêu chí bằng dữ liệu từ tool, chẳng hạn `assignee_id` hợp lệ trên đúng ticket #42. Với mục tiêu cần phán xét, lưu tài liệu bằng chứng và chuyển sang chờ người có thẩm quyền xác nhận khi tiêu chí yêu cầu. Mất quyền truy cập hoặc API trả lỗi không được diễn giải thành “ticket trống”. Nếu chat gốc đã bị xóa hoặc quyền giao kết quả đã đổi, ghi trạng thái giao bị chặn để đối soát; không tự chuyển nội dung sang chat mặc định.

**Nếu worker dừng sau khi đã nhận việc**, giữ quy ước phục hồi của inbox. Một hàng kiểm tra đang chạy dở phải được đối soát khi khởi động, đóng lần cũ và tiến phiên bản trước khi xếp lần mới. Đọc trạng thái ticket có thể thử lại. Nếu đã gửi, sửa hoặc giao việc ra ngoài, ưu tiên biên nhận hoặc idempotency key ở đích. Khi chưa biết phía đích đã thực hiện chưa, chuyển sang chờ đối soát và hiển thị một blocker. Khoá SQLite bảo đảm chống xếp trùng trong runtime; kết quả giao nhận bên ngoài có hợp đồng riêng. [Khôi phục inbox](../../crates/agent/src/agent_message_store/queries.rs) · [Khôi phục outbox](../../crates/server/src/channels/outbox.rs)

## Quyền, khả năng phản hồi và chi phí

- **Quyền đi theo công việc.** Chỉ lượt operator có thẩm quyền mới khởi tạo việc theo dõi trong MVP. Server gắn bot, chat, nguồn, quyền và đích trả lời từ ngữ cảnh thực thi. Worker nhận nguồn `heartbeat` riêng, kiểm tra quyền hiện tại ở mỗi lần dùng tool và trước tác động có hệ quả. Một tin trong kênh ngoài, một kết quả tool hoặc chính lời nhắc hẹn đều không thể mở rộng quyền. Nếu cần quyền mới, đặt câu hỏi trong chat gốc, chuyển sang `waiting_input` và giải phóng worker. [Quy tắc an toàn](../features/safety.md) · [Nguồn yêu cầu](../../crates/agent/src/action_origin.rs)
- **Ưu tiên operator.** Tách lượt xử lý nền khỏi lượt chat đang hoạt động. Nạp ngữ cảnh tối thiểu của đúng nguồn, dùng lane nền có giới hạn song song, ghi kết quả về chat gốc qua cơ chế thông báo. Tín hiệu timer không phải tin nhắn steering. Khi operator sửa phạm vi giữa lượt, kiểm tra lại phiên bản trước hành động kế tiếp và trước khi giao kết quả. Nếu operator yêu cầu “tắt heartbeat” qua chat, ngừng nhận lượt mới, hủy lượt đang chờ và yêu cầu hủy lượt đang chạy ở ranh giới an toàn; hiển thị biên nhận của hành động đã diễn ra. [Chat và steering](../features/chat.md) · [Admission của Main](../../crates/agent/src/engine/assistant_runs/admission.rs)
- **Hạn chế chi phí và tiếng ồn.** Mặc định thử nghiệm một giờ, một lượt heartbeat đang chạy cho mỗi cài đặt và tối đa năm mục tiêu cùng phạm vi mỗi lô. Đây là tham số khởi đầu cần đo. Bỏ qua mục tiêu dừng, chưa đến lượt, chờ người trả lời hoặc khi cổng ngân sách hiện hữu chặn. Khi provider hoặc nguồn lỗi, backoff có giới hạn và để lại trạng thái cho operator. Khi tắt hoặc hết ngân sách, giữ các mốc quá hạn để xử lý sau khi đủ điều kiện, tránh tạo lại cùng một cảnh báo mỗi 15 giây. Quy tắc im lặng chặn cả tin tiến độ tự phát của lượt nền; chỉ kết quả đã được quyết định mới đi ra ngoài. [Ngân sách và quy tắc chạy](../features/safety.md) · [Routine và Attention](../features/team.md)

## Lộ trình và tiêu chí quyết định

| Bước đề xuất | Phần tích hợp | Điều kiện nghiệm thu |
| --- | --- | --- |
| 1. Một mục tiêu chạy xuyên suốt | Migration mới ở `crates/common`, kho mục tiêu và API tool ở `crates/agent`, nhịp dispatcher và lượt Main có nguồn riêng. Dino tự nhận việc từ chat và đặt mốc theo dõi. Operator có thể xem hoặc dừng bằng lời. Bắt đầu bằng nguồn chỉ đọc và phản hồi trong chat gốc. | Cài mới hoặc nâng cấp thiếu cấu hình: heartbeat đã bật trước tin nhắn đầu tiên. Chưa có việc đến hạn: 0 lượt LLM, 0 tin nhắn. Giao việc bằng lời thường: lịch được tạo mà không hỏi thiết lập. Tắt rồi khởi động lại: vẫn tắt. Một blocker qua hai kỳ: một câu hỏi. Mục tiêu đủ điều kiện đọc đúng nguồn và lưu bằng chứng; operator vẫn nhắn được trong lúc Dino làm việc. |
| 2. Lời hẹn một lần và phục hồi | Bổ sung `wake_at` trên cùng đường ghi nhận; dedupe theo phiên bản, hủy/sửa, phục hồi và thông báo. | Ticket đã có người nhận trước hạn thì im lặng theo yêu cầu; còn trống thì đúng chat nhận một thông báo. Hai dispatcher, timer trùng heartbeat, restart và hủy giữa lượt đều có kết quả xác định. |
| 3. Pilot với công việc thật | Gắn trace, usage, Attention. Mở rộng sang tác động có biên nhận hoặc task con sau khi thử nguồn chỉ đọc. Dùng cùng bộ ticket và thời gian đến hạn để so sánh với một routine định kỳ. | Đo độ trễ từ hạn tới lúc kiểm tra; tỷ lệ mục tiêu đến hạn được rà kể cả các mục tiêu không sinh run; lượt/token trên mỗi mục tiêu có tiến triển; số cảnh báo trùng, cảnh báo bị bỏ sót và số lần báo sai chat. Kiểm tra hoàn tất bằng nguồn ticket. |

Pilot cần có ca quyền bị thu hồi, hai hội thoại thuộc hai phạm vi khác nhau, một mục tiêu luôn lỗi trong khi các mục tiêu khác vẫn đến hạn và máy ngoại tuyến lúc đến hẹn. Điều kiện dừng pilot ngay gồm giao thông tin sai chat hoặc lặp tác động bên ngoài chưa được đối soát. So sánh chi phí theo lượt có tiến triển và độ trễ thực tế trước khi chọn chu kỳ mặc định cho sản phẩm.

**Kiểm tra đã làm khi nghiên cứu.** Một mô phỏng SQLite tạm với hai kết nối đồng thời đã kiểm tra bốn trường hợp: đóng kết nối giữa giao dịch chưa commit giữ nguyên hẹn; heartbeat tranh timer chỉ tạo một tin; mở lại cơ sở dữ liệu sau commit không tạo thêm tin; tạm dừng làm kết quả của phiên bản cũ mất hiệu lực trước khi xuất thông báo. Mô phỏng chỉ kiểm tra thứ tự giao dịch đề xuất. Chi phí mô hình, độ trễ khi server bận, chính sách quyền và giao nhận qua kênh thật còn cần kiểm thử qua runtime.
