# Kế hoạch phát triển always-on cho RushDino

Đề xuất ngày 11/12/2026, đối chiếu working tree `dev` tại `bd530fdf7`. Mục tiêu đầu tiên là để người dùng nói trong chat với Main “hai giờ nữa kiểm tra task này, chỉ báo nếu vẫn chưa có người nhận”. Main lưu lời hẹn ngay. Sau khi server khởi động lại, lời hẹn còn hiệu lực, được kiểm tra một lần và kết quả cần báo quay về đúng chat. Board là nguồn đọc đầu tiên vì đã có ID task và trường `assigned_agent`. [Thiết kế heartbeat và prompt](heartbeat-architecture.md) · [Dữ liệu Board](../../crates/agent/src/bot_tasks.rs)

**Cập nhật triển khai 11/12.** Working tree đã có năm phần bên dưới. Test qua HTTP dùng model mô phỏng, hai chat riêng và một lần khởi động lại. Test xác nhận một task báo về đúng chat, một task kết thúc im lặng và một lời hẹn bị hủy trong lúc chờ model. Lịch theo dõi hiện đọc trường người nhận của Board. Kiểm chứng dịch vụ chạy nền trên từng hệ điều hành vẫn là điều kiện phát hành. [Test qua HTTP](../../crates/server/tests/it/heartbeat.rs) · [Quy tắc vận hành](../features/operations.md) · [Vòng đời Desktop](../features/desktop-app.md)

## Thứ tự bàn giao

| Mốc | Bàn giao | Phụ thuộc |
| --- | --- | --- |
| M1 | Giao event, routine và kết quả đồng đội bền qua restart | Làm trước để dùng lại đường ghi inbox |
| M2 | Routine của Main trả đúng nơi và thực sự im lặng khi rỗng | Có thể bắt đầu cùng M1 |
| M3 | Main nhận lời hẹn bằng chat và thực hiện một lần trên Board | Dùng giao dịch của M1 và cách giao kết quả của M2 |
| M4 | Heartbeat bật sẵn, rà mục tiêu dài hạn và phục hồi khi nguồn lỗi | Dùng cùng mục tiêu và worker với M3 |
| M5 | Lưu sự kiện tiến trình kết thúc và vận hành khi thoát Desktop | Phần tiến trình dùng M1. Phần vòng đời server có thể làm độc lập |

M3 là mốc demo đầu tiên cho người dùng. Hoàn tất M4 cho phép giao cả việc có giờ hẹn lẫn việc cần tiếp tục theo dõi. M5 cùng bộ kiểm thử phục hồi là điều kiện để công bố hỗ trợ always-on khi thoát ứng dụng.

Một lần đánh thức được tính theo mục tiêu và phiên bản. Nếu server dừng sau khi đã đọc nguồn nhưng trước lúc ghi kết quả, worker có thể phải đọc lại. Cam kết kiểm thử là một kết quả đã ghi và tối đa một thông báo cho lần hẹn đó. Tác động ra dịch vụ ngoài cần biên nhận riêng ở đích.

## M1 · Sửa các điểm có thể giao trùng hoặc mất kết quả

- **Event trigger.** Khi có khóa sự kiện từ bên phát, kiểm tra khóa và cooldown, ghi inbox, cập nhật trigger và lưu biên nhận trong cùng giao dịch SQLite. Dùng ràng buộc duy nhất cho lần giao thành công của mỗi cặp trigger và khóa. Vẫn lưu được các lần bị lọc hoặc bị chặn. Với cơ sở dữ liệu cũ đã có bản giao trùng, giữ lịch sử và nạp một khóa đại diện trước khi bật ràng buộc. Bên phát cần gửi một khóa ổn định để hai lần gửi lại được nhận diện là cùng sự kiện. [Event trigger](../../crates/agent/src/event_triggers.rs)
- **Routine.** Dùng ID routine và hạn gốc của kỳ chạy làm khóa. Ghi tin inbox, lịch sử chạy và hạn kế tiếp cùng giao dịch. `Run now` là một yêu cầu riêng, có thể được người dùng chủ động gọi hai lần. Chỉ đánh thức worker sau commit. [Giao routine](../../crates/agent/src/agent_loops/dispatch.rs)
- **Kết quả đồng đội.** Ghi trả lời và chuyển yêu cầu sang `processed` cùng giao dịch, dựa trên mẫu đã có cho kênh chat. Nếu bot đã tạo xong kết quả và server dừng trước lúc giao, phục hồi từ kết quả đã lưu. Khi một thao tác bên ngoài có kết quả chưa rõ, dùng biên nhận để đối soát hoặc báo blocker cho Main. [Kho inbox](../../crates/agent/src/agent_message_store/send.rs) · [Worker](../../crates/agent/src/inbox_dispatcher/turn.rs)
- **Nghiệm thu.** Cho hai worker xử lý cùng kỳ hẹn hoặc cùng khóa sự kiện. Dừng server trước và sau mỗi commit rồi gửi lại. Kết quả phải có một tin đánh thức cho một kỳ hẹn, một kết quả về Main cho một yêu cầu đã hoàn tất, và đủ lịch sử để nhận diện phần còn dở. Chạy cả trên bản dữ liệu nâng cấp có lịch sử trùng.

## M2 · Giao đúng chat và giữ im lặng từ đầu đến cuối lượt

Lưu đích trả lời khi một routine được tạo từ chat. Runtime lấy đích từ lượt đã xác thực. Routine cũ và routine tạo qua API không có chat gốc tiếp tục dùng đích mặc định hiện tại. Nếu đã biết chat gốc nhưng chat bị xóa hoặc mất quyền, ghi việc giao bị chặn. Dùng một lượt nền tách khỏi luồng chat đang hoạt động, giữ trace và chi phí ở lịch sử chạy. Khi có kết quả, runtime quyết định công bố rồi mới ghi tin hoặc phát thông báo tới chat. Quyết định này áp dụng cả với sự kiện streaming và tin tiến độ. [Main nhận việc](../../crates/agent/src/engine/assistant_runs/admission.rs) · [Ghi kết quả lượt](../../crates/agent/src/engine/turn_pipeline.rs) · [Thông báo](../../crates/common/src/user_notifications.rs)

**Nghiệm thu.** Tạo routine trong chat A, chuyển sang chat B, lần lượt cho model trả kết quả hữu ích và `[NO_UPDATE]`. A chỉ nhận kết quả hữu ích, B nhận 0 tin. Lượt rỗng vẫn có biên nhận `quiet`, có thể tính phí model, và để lại 0 tin, 0 token streaming hiển thị, 0 thông báo cho người dùng. Kiểm tra với Main, bot đồng đội và routine cũ.

## M3 · Theo một lời hẹn từ chat tới lúc hoàn tất

1. Thêm migration cho mục tiêu và lần kiểm tra. Lưu yêu cầu gốc, chủ sở hữu, chat và phạm vi quyền, ID nguồn, điều kiện cần kiểm tra, điều kiện cần báo, hạn UTC, trạng thái và phiên bản. Cho Main công cụ tạo, xem, đổi giờ, tạm dừng, tiếp tục, hủy trong chat riêng của operator. Runtime lấy quyền từ lượt đã xác thực để nội dung ticket hoặc tin gửi từ kênh ngoài không thể tự tạo lịch. Retry cùng thao tác tạo trả về cùng mục tiêu. Chỉ xác nhận đã hẹn sau khi SQLite ghi thành công.
2. Dispatcher kiểm tra `wake_at` ở nhịp 15 giây hiện có. Ghi lần kiểm tra và tin inbox trong một giao dịch với khóa `(goal_id, generation)`. Worker kiểm tra lại phiên bản, trạng thái và quyền trước khi gọi model và trước khi công bố. Dùng prompt nền có sẵn của sản phẩm, cho phép đọc đúng Board task và ghi kết quả. Kết quả gồm ID task, thời điểm đọc và giá trị `assigned_agent`. Runtime kiểm tra bằng chứng và điều kiện báo. [Dispatcher](../../crates/agent/src/inbox_dispatcher/mod.rs) · [Prompt đề xuất](heartbeat-architecture.md#prompt-khi-dino-thức-dậy)
3. Kết thúc lời hẹn một lần khi đã kiểm tra thành công. Lưu kết quả và ý định thông báo trong cùng giao dịch, dùng khóa ổn định khi giao lại. Nếu mất model hoặc nguồn bị lỗi, giữ việc còn mở, ghi lỗi và lùi thời điểm thử lại. Cho phép một mục khác tiếp tục. Nếu máy ngủ qua hạn, kiểm tra khi server trở lại và ghi rõ giờ quan sát thực tế. Chỉ kết luận trạng thái ở giờ đã hẹn nếu nguồn cung cấp lịch sử tại thời điểm đó.

**Nghiệm thu.** Dùng đồng hồ điều khiển được. Giao hẹn lúc 10:10, restart lúc 11:10, tới 12:10. Task chưa có người nhận thì chat gốc nhận đúng một tin. Task đã có người nhận thì kết thúc im lặng. Hủy trước hạn tạo 0 lượt model. Sửa hạn hoặc hủy trong khi model đang chạy phải chặn kết quả của phiên bản cũ. Chat vẫn nhận được tin mới của người dùng trong lúc worker chờ nguồn.

Khi mở rộng sang ticket bên ngoài, thêm từng nguồn qua kết nối hiện có. Mỗi nguồn cần trả được ID, thời điểm đọc, trường dùng để kiểm tra điều kiện và lỗi mất quyền. Chạy lại cùng các ca với một ticket thử trên kết nối đó trước khi đưa tên dịch vụ vào danh sách hỗ trợ.

## M4 · Bật heartbeat theo giờ ngay khi server khởi động

Tạo cấu hình mặc định bật cho Main khi cài mới hoặc nâng cấp, trước tin nhắn đầu tiên. Hệ thống cung cấp prompt và nhịp rà một giờ. Ghi lại lựa chọn tắt nếu người dùng chủ động tắt qua chat. Mỗi kỳ chỉ chọn mục tiêu đang hoạt động và đến lượt. Mục tiêu có hẹn giờ cụ thể trong tương lai đợi đến hạn đó. Heartbeat và timer cùng đến hạn dùng chung khóa của M3. Chỉ gom công việc cùng chat và cùng phạm vi quyền. Lấy mục quá hạn lâu nhất trước, giới hạn kích thước lô và lưu tiến độ để các mục phía sau vẫn được xử lý.

Phân biệt hai yêu cầu ngay từ lúc nhận việc. “Hai giờ nữa kiểm tra” kết thúc sau một lần kiểm tra thành công. “Theo dõi đến khi có người nhận” tiếp tục hẹn lần tới cho tới khi có bằng chứng hoàn tất. Worker dùng model khả dụng theo cấu hình hiện hành của Main, áp dụng ngân sách và giãn khoảng thử lại khi mất kết nối. Chỉ hỏi người dùng khi cần quyết định hoặc quyền mới. Dùng lại cùng mục Attention nếu blocker còn hiệu lực. Dreaming tiếp tục chạy theo lịch học riêng và chọn model của từng bot. [Lịch Dreaming](../../crates/server/src/dream_schedule.rs) · [Attention](../../crates/server/src/attention_service.rs)

**Nghiệm thu.** Cài mới, để trống nhiều kỳ, xác nhận heartbeat bật và có 0 lượt model. Hai mục tiêu ở hai chat riêng không xuất hiện trong cùng prompt. Timer trùng heartbeat chỉ sinh một lần kiểm tra. Một mục mất quyền và một mục đang chờ model không ngăn mục đủ điều kiện được xử lý. Qua nhiều kỳ offline, mỗi mục còn hiệu lực chỉ được đánh giá lại một lần khi khôi phục. Thử tắt, restart, bật lại và xác nhận mục đã hủy vẫn đóng.

## M5 · Khôi phục sự kiện tiến trình và vòng đời server

**Tiến trình nền.** Supervisor ghi sự kiện kết thúc đủ điều kiện vào SQLite ngay khi có kết quả. Lưu ID tiến trình, lượt và chat sở hữu, trạng thái đã được bot quan sát, cùng phần kết quả tối thiểu cần giao. Broadcast giúp xử lý sớm. Worker cũng đọc lại bản ghi chưa giao khi khởi động hoặc khi engine trở lại. Hoàn tất bản ghi và ghi inbox cùng giao dịch. Giữ quy tắc hiện tại cho tiến trình bị người dùng dừng, timeout và server shutdown. Khi server mất trước lúc ghi nhận kết quả, đối soát nhật ký trạng thái và ghi rõ nếu chưa xác định được kết cục. [Supervisor](../../crates/agent/src/background_processes/supervisor.rs) · [Điều kiện đánh thức](../../crates/agent/src/process_wake.rs) · [Worker server](../../crates/server/src/background_workers.rs)

**Desktop.** Ưu tiên kết nối server từ xa đã chọn. Với cài đặt local, đề xuất Desktop tự kết nối hoặc khởi động dịch vụ theo người dùng trên nền tảng hỗ trợ, qua các adapter CLI đã có. Khi chuyển từ server con sang dịch vụ, bàn giao cùng thư mục dữ liệu, xác thực đúng server và chỉ để một tiến trình sở hữu scheduler. Nếu hệ điều hành chỉ cho chạy cùng Desktop, hiển thị giới hạn đó tại nơi nhận lời hẹn. Máy ngủ hoặc tắt sẽ xử lý bù khi mở lại. Muốn đúng giờ trong lúc máy tắt cần một server độc lập đang chạy. [Vòng đời Desktop](../../crates/desktop/src/client/backend.rs) · [Dịch vụ theo nền tảng](../../crates/cli/src/service/mod.rs)

**Nghiệm thu.** Cho worker đọc chậm, dừng giữa ghi sự kiện và giao inbox, ngắt engine rồi nối lại. Mỗi tiến trình đủ điều kiện và chưa được quan sát tạo một lượt. Kiểm tra riêng thoát ứng dụng khi máy vẫn thức, máy ngủ qua hạn, mở lại Desktop và server từ xa. Kiểm từng hệ điều hành trước khi công bố hỗ trợ chế độ chạy nền tương ứng.

## Điều kiện phát hành

- Chạy E2E từ tin nhắn của người dùng qua tool, SQLite, dispatcher, worker và chat đích, với đồng hồ điều khiển được, provider mô phỏng và `RUSHDINO_HOME` tạm. Lặp ca can thiệp trước/sau commit, hai worker tranh việc, mất mạng, thu hồi quyền và nâng cấp dữ liệu cũ. Chạy bộ kiểm tra của repo và cập nhật quy tắc Team, Chat, Operations theo hành vi đã nghiệm thu. [Bộ kiểm tra](../../scripts/check.sh) · [Team](../features/team.md) · [Chat](../features/chat.md) · [Operations](../features/operations.md)
- Theo dõi số việc đến hạn, đã nhận, đang chờ thử lại và bị chặn, độ trễ từ hạn đến khi vào inbox và từ inbox đến lúc có kết quả, số lượt model khi rỗng, số tin trùng hoặc sai chat. Với server rảnh, kiểm tra độc lập việc xếp lịch trong một nhịp quét 15 giây và thời gian model trả kết quả. Giữ tiêu chí bắt buộc là 0 lượt model khi rỗng, 0 tin sai chat, 0 tin trùng trong các ca phục hồi đã mô tả.
