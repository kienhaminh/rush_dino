# Context Hub đợt đầu — từ file đính kèm đến nguồn của câu trả lời

## Phạm vi

Người dùng gửi một hoặc nhiều file trong chat desktop của Main, chat trực tiếp với một bot hoặc chat theo file Space. Một lần gửi mang nội dung và phiên bản cụ thể. Bot đọc nguồn trong cuộc trao đổi được phép và kết quả có liên kết mở lại đúng các nguồn nó đã đọc. Đợt này bàn giao kết quả qua câu trả lời trong chat. Kho cho file đầu ra của bot và quản lý bộ tài liệu phát hành là các bước sau. [Thiết kế tổng thể](space-context-hub.md)

## Kế hoạch thực hiện và nghiệm thu

1. **Lưu và tiếp tục upload.** Desktop tính SHA-256 trên file đã mở, khai báo tên, số byte, cuộc trò chuyện và digest với server. Server cấp cùng ID cho cùng bộ thông tin, trả về số byte đã ghi bền. Mỗi phần tối đa 1 MiB có offset tường minh. Phát lại một phần giống hệt được chấp nhận, dữ liệu khác tại cùng offset bị từ chối. Bước hoàn tất kiểm kích thước và digest trước khi công bố phiên bản. Hai file trùng tên nhưng đổi nội dung tạo hai ID riêng.
2. **Gửi vào đúng nơi.** Chat trên cùng máy và chat qua server từ xa đều đi qua đường lưu phiên bản cho file đính kèm. Desktop chỉ chuyển tham chiếu vào tin sau khi server xác nhận file hoàn chỉnh. Đích hội thoại gắn với thao tác gửi từ đầu. Nhánh gửi thư mục hiện có giữ hợp đồng cũ.
3. **Đọc và dẫn nguồn.** Tool `context_source` lấy phạm vi từ runtime, trả phần nội dung hữu hạn, digest và tên nguồn. Bot đọc tiếp theo offset khi cần. RushDino ghi nhận các lần đọc thành công của lượt đó và bổ sung liên kết vào kết quả cuối. Click trong desktop tải byte của revision qua kết nối đã xác thực và kiểm lại checksum.
4. **Kiểm thử trên đường chạy thật.** Dùng hai cuộc trò chuyện, hai file trùng tên khác nội dung, server trên localhost, runtime home tạm và provider mô phỏng. Ngắt kết nối sau khi server đã ghi nhưng trước khi client nhận phản hồi cho một phần và cho yêu cầu hoàn tất. Dừng tiến trình server trong lúc upload và sau khi hoàn tất, chạy lại với cùng DB, kiểm số byte, trạng thái và phiên bản. Cho bot thật của runtime gọi tool, kiểm đầu vào mà provider nhận, câu trả lời lưu trong chat và việc mở lại nguồn qua phiên server sau. Chạy kiểm tra dự án sau các ca tập trung.

## Quyết định lưu trữ cho đợt này

SQLite giữ metadata và các phần byte của bản đính kèm. Transaction đảm bảo phần đã xác nhận và offset khớp nhau khi server dừng. Thay đổi này tận dụng cùng cơ chế bảo vệ và backup DB của bản cài, đổi lại kích thước DB sẽ tăng cùng dung lượng attachment. Tách blob ra kho file riêng cần đo dung lượng và thời gian backup trước khi mở rộng. Việc khởi động lại trên cùng ổ đĩa và việc phục hồi sang máy khác từ backup là hai phép thử riêng.

## Khi mất kết nối

| Thời điểm | Người dùng và bot sẽ thấy gì |
| --- | --- |
| Mất mạng khi đang soạn, trước khi bấm Gửi | Desktop lưu chữ đang gõ và bản sao file đã chọn theo từng chat. Mở lại đúng chat trên cùng máy sẽ thấy bản nháp để sửa tiếp. Chỉ thao tác Gửi mới chuyển tin sang hàng đợi giao cho bot. |
| Mất mạng khi gửi một phần file | Bot chưa nhận tin. Desktop giữ bản sao và tự thử lại khi kết nối được. Server trả offset đã ghi cho đúng phiên bản. File dở quá 24 giờ sẽ được thu hồi khi có lần khai báo upload tiếp theo. |
| Server đã nhận tin nhưng desktop mất phản hồi | Sau khi upload xong, desktop ghi nội dung tin, link revision và mã yêu cầu vào bản nháp trên ổ đĩa trước khi yêu cầu server nhận tin. Gửi lại cùng bản nháp tới cùng server dùng đúng các giá trị đó, kể cả khi bản gốc trên máy đã bị xóa. Server trả lại lượt xử lý đã nhận. |
| Mở lại sau khi server khởi động lại | Lịch sử đã ghi, link và nội dung của revision nằm trong cùng DB. Link trong câu trả lời cũ mở đúng byte ngay cả khi có tài liệu mới trùng tên. |
| Thoát hẳn desktop trước khi gửi xong | Khi người dùng bấm Gửi, desktop sao chép từng file thường vào thư mục riêng và ghi đích hội thoại. Thao tác thoát bình thường chờ bản sao ghi xong. Sau khi mở lại, app tự tiếp tục khi kết nối đúng server, kể cả khi file gốc đã đổi hoặc bị xóa. Nếu server đã nhận tin, mã yêu cầu cũ trả về cùng lượt xử lý. Desktop xóa bản nháp sau khi nhận được xác nhận. |

## Bằng chứng kiểm thử

- [Kiểm thử đường đi của nguồn](../../crates/server/tests/it/context_hub.rs) chạy server thật với DB tạm. Một proxy trên localhost ngắt kết nối sau khi server đã ghi. Bài thử dừng tiến trình hai lần, tiếp tục upload trên cùng DB, rồi đối chiếu byte của hai file cùng tên và kiểm tra nguồn trong lịch sử. Các lượt chat dùng provider mô phỏng để kiểm tra chính xác dữ liệu runtime đưa cho mô hình và link nó trả cho người dùng.
- [Kiểm thử nhận tin sau khi mất phản hồi](../../crates/server/tests/it/context_hub_admission.rs) gửi lại cùng yêu cầu qua endpoint giao việc cho bot và endpoint chat theo file Space. Các ca kiểm tra số lượt xử lý, nội dung trong lịch sử, gửi đồng thời và xung đột khi đổi đích hoặc nội dung.
- [Kiểm thử desktop](../../crates/desktop/src/client/context_sources.rs) mô phỏng lỗi HTTP tạm thời, xóa file gốc sau khi chuẩn bị tin, gửi lại cùng nội dung và mã yêu cầu, rồi tải lại bản gốc bằng client mới. Giao diện hiển thị file đã tải trong trình quản lý file của hệ điều hành.

### Kiểm tra trực tiếp trên desktop macOS ngày 10/12/2026

Ca này dùng ứng dụng RushDino, server tích hợp với SQLite riêng và một provider mô phỏng trên localhost. Một proxy điều khiển kết nối của riêng app để tạo hai thời điểm mất mạng.

1. Chọn `attachment.txt` chứa `ALPHA-731`, ngắt kết nối, bấm Gửi rồi thoát ngay bằng Cmd-Q. Tiến trình đã dừng. Server có 0 lượt xử lý và 0 nguồn. Đổi nội dung ở cùng đường dẫn thành `BETA-912`.
2. Mở app khi vẫn offline, rồi cho proxy chuyển yêu cầu tới server và bỏ phản hồi HTTP 200 của lần gửi tin đầu tiên. Server đã xử lý xong một lượt. Thoát app lần nữa khi bản nháp vẫn còn trên đĩa.
3. Cho kết nối hoạt động và mở lại app. Desktop tự gửi lại yêu cầu. SQLite có đúng 1 tin người dùng, 1 lượt xử lý đã hoàn tất và 1 câu trả lời hiển thị. Hàng đợi bản nháp đã trống. Cả hai lần mở lại đều không cần chọn file hoặc bấm Gửi lần nữa.
4. Bấm link `attachment.txt` trong câu trả lời. Finder chọn file vừa tải, Quick Look hiển thị `ALPHA-731`. SHA-256 của file được mở và byte lưu trên server cùng là `1c08c3df9752f839515abb6b291a7ce4713d2e2318aac72212c86785f5ed9e40`. File tại đường dẫn gốc lúc này có SHA-256 `1ee6b96106a47ab82005ec4966cbcc8a1d7bc02286aa8c63870f2b0e63a86859`.

Trong đợt kiểm tra tin đã bấm Gửi ở trên, cả 8 ca tích hợp Context Hub và 422 bài test desktop đều đạt. Rustfmt, Clippy và quy tắc repo cũng đạt. Còn một ca lỗi ở [kiểm thử chi tiết trace](../../crates/server/tests/it/traces.rs). Trường `botServices` trả về `null` trong khi bài test chờ danh sách có một phần tử.

### Kiểm tra bản nháp trước khi bấm Gửi

Trên app macOS thật với server tích hợp và provider mô phỏng trên localhost, chat Dino và Draft Peer có hai nội dung nháp khác nhau. Chỉ Dino có file `attachment.txt`.

1. Soạn hai dòng tiếng Việt trong Dino và chọn file chứa `ALPHA-731`. Chuyển sang Draft Peer, gõ một bản nháp riêng, rồi quay lại Dino. Nội dung và file hiển thị đúng từng chat.
2. Ngắt kết nối, gõ thêm vào dòng thứ hai, rồi thoát bằng Cmd-Q khi chưa bấm Gửi. Sau khi tiến trình đã dừng, sửa file trên máy thành `BETA-912`. Mở lại khi vẫn offline. Ô soạn của Dino hiện nguyên hai dòng, kể cả phần gõ sau khi mất mạng, cùng chip `attachment.txt`.
3. Nối mạng và kiểm tra lại cả hai chat. SQLite của server vẫn có **0 tin nhắn, 0 nguồn, 0 lượt xử lý**. Bản nháp chỉnh sửa nằm trên máy. Worker giao tin chỉ đọc hàng đợi dành cho các tin đã bấm Gửi.
4. Bấm Gửi một lần trong Dino. Server ghi **1 tin người dùng, 1 nguồn, 1 lượt hoàn tất và 1 câu trả lời hiển thị**. Bấm link trong câu trả lời và mở Quick Look thấy `ALPHA-731`. SHA-256 của bản vừa mở khớp với bản chọn ban đầu. Sau khi thoát app, hàng đợi đã trống, bản sao ở kho nháp được dọn và bản nháp của Draft Peer vẫn còn.
5. Trong Draft Peer khi offline, chọn cùng lúc `1-notes.txt` (32 MiB) và `2-revision.txt` (9 byte) rồi thoát ngay bằng Cmd-Q. Mở lại khi vẫn offline thấy đúng chat, nguyên câu đang gõ và cả hai file theo thứ tự đã chọn. Server vẫn chỉ có lượt xử lý từ lần bấm Gửi ở bước 4.

Lần chạy `scripts/check.sh` cho bản nháp trước khi gửi đạt 429 bài test desktop, rustfmt, Clippy và quy tắc repo. Hai bài test `gathering_pages_resume_and_leave_new_traffic_for_the_next_run` (agent) và `events_wake_on_app_commits_below_200ms_and_ignore_other_conversations` (server) lỗi trong lần chạy chung rồi đạt khi chạy riêng.

## Đề xuất đợt tiếp theo — mở lại đúng file bot đã giao

Hiện tại, bot có thể ghi file vào Space và gọi `space.save_result`. Server kiểm tra file tồn tại rồi lưu đường dẫn, tiêu đề, bot và chat. Desktop mở file đang nằm ở đường dẫn đó. Nếu bot giao báo cáo hôm nay rồi ghi đè cùng tên ngày mai, người dùng bấm Result cũ có thể thấy số liệu mới. Nguồn đầu vào đã có revision bất biến, nên khoảng trống tiếp theo là lưu cả bản báo cáo khi giao. [Đường ghi Result](../../crates/server/src/spaces/store.rs) · [Đường mở trong desktop](../../crates/desktop/src/views/spaces/mod.rs)

**Phạm vi đầu tiên.** Trong chat theo file của một Space, người dùng gửi bảng CSV, bot đọc qua `context_source`, tạo `bao-cao.md` trong cùng Space và giao lại qua chat. Chat và **Space → Results** đều mở đúng bản báo cáo đã giao. Từ đó người dùng mở lại được đúng bản CSV bot đã đọc.

| Bước | Thay đổi cần làm |
| --- | --- |
| 1. Lưu phiên bản đầu ra | Mở rộng `save_result` cho file thường. Đọc bằng cơ chế kiểm tra đường dẫn của Space, tạo bản sao bất biến bằng kho byte và SHA-256 hiện có. Nếu file đổi trong khi sao chép, báo xung đột để bot đọc lại. Mỗi lần giao có mã ổn định để thử lại khi mất phản hồi. Hai lần giao có chủ đích vẫn có hai biên nhận dù trùng byte. |
| 2. Gắn nguồn và ghi nhận việc giao | Khi công bố, ghi Result, revision đầu ra, bot, chat, lượt chạy và các revision đầu vào đã đọc tới thời điểm đó. Runtime cung cấp các ID theo phạm vi của lượt. Chỉ hiển thị Result khi cả bản sao lẫn các liên kết đã ghi bền. Ghi việc cần giao vào chat trong cùng giao dịch với Result để có thể gửi tiếp sau khi server dừng, dùng lại mã giao để tránh hiện hai lần. [Nơi ghi nhận lượt đọc](../../crates/server/src/agent_tools/context_source.rs) |
| 3. Mở từ chat và Results | Link trong tin trả lời và mục Results dùng cùng revision. Tách thao tác “Mở bản đã giao” và “Mở file đang làm việc” khi cả hai còn tồn tại. Giữ ngữ nghĩa đường dẫn hoặc URL cho Result cũ, vì file hiện tại không chứng minh được nội dung ở thời điểm giao trước đây. |

**Nghiệm thu đề xuất**

- Trên app thật, gửi CSV bản A, nhận báo cáo, sửa CSV và báo cáo thành bản B. Mở từ cả chat lẫn Results phải ra báo cáo A, bấm nguồn phải ra CSV A. Giao tiếp bản B ở cùng đường dẫn và mở lại từng lần để đối chiếu checksum.
- Bỏ phản hồi sau khi lưu Result, dừng server trước khi tin trả lời xuất hiện và mở lại desktop. Khi thử lại phải có một Result và một tin giao cho cùng lần công bố. Bản ghi dở không xuất hiện trong Results.
- Thử đọc từ bot hoặc hội thoại ngoài phạm vi. Cả nội dung, tên file và danh sách nguồn chỉ hiển thị cho bên có quyền. Bản nháp chưa bấm Gửi vẫn chỉ nằm trên máy người soạn.
- Backup sau khi giao, phục hồi vào một thư mục dữ liệu trống rồi mở lại cả báo cáo và CSV khi đường dẫn làm việc cũ đã mất. Đối chiếu hai checksum, nguồn, bot và chat. Đây là phép thử độc lập với khởi động lại trên cùng ổ đĩa.

Sau khi đạt các ca trên, ưu tiên **danh mục tài nguyên theo Space** để tìm và xem các lần giao theo file, bot hoặc chat. Kế tiếp là **bàn giao đúng revision cho bot khác** với đích và quyền đọc rõ ràng. Tìm theo nội dung và phát hành các bộ tài liệu cho bot dùng có thể xây tiếp trên các revision đã kiểm chứng.
