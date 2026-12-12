# Kế hoạch triển khai Hybrid Space

Đề xuất ngày 12/12/2026. Đã đối chiếu với `dev` tại `7d9dfd26b` và nhánh video editor tại `ed6534a5b`. Các tên bảng, lệnh và trạng thái mới dưới đây là đề xuất. Tài liệu [Spaces](../features/spaces.md) mô tả hành vi hiện có.

**Mục tiêu đầu tiên** là mở một Space trên server từ xa, sửa `Script.md` trên server và mở `Footage/Interview.mov` trên Mac trong cùng một cây thư mục. Khi Mac tắt, bot vẫn sửa được kịch bản. Khi Mac kết nối lại, công việc đã được phép có thể tiếp tục đúng một lần. Không có byte video nào được gửi lên server trong luồng này.

## Phạm vi bản thử đầu tiên

| Mốc | Đã triển khai | Phần còn lại |
| --- | --- | --- |
| 1 | Danh mục riêng cho nhánh `@local`, giữ nguyên cây server. Merge giữ danh mục đích, Replace thu hồi quyền. | Dùng ID cho toàn bộ cây server và các tham chiếu thay cho một số đối chiếu theo path. |
| 2 | Mỗi Space liên kết một thư mục. Máy khác thấy danh mục gần nhất. Desktop kiểm tra lại thư mục, quét ngoài luồng giao diện và bỏ qua lần gửi trùng liên tiếp. | Đồng bộ thay đổi theo sự kiện, chia trang cho danh mục lớn và cho phép trộn hai nơi lưu trong một thư mục logic. |
| 3 | Đọc, tạo, sửa, đổi tên và đưa vào thùng rác ở máy sở hữu. Lưu nguyên tử qua app giữ ID. Chặn gửi vùng chọn local qua chat và đọc qua MCP. | Xử lý file được editor ngoài thay thế nguyên tử khi đã có lịch sử. Thử nghiệm xuất video với media thực trên hai máy. |
| 4–5 | Bot tạo thư mục và file dự án theo mẫu, kiểm tra file, đọc văn bản tối đa 32 KiB và render video ngay khi liên kết thư mục. Hỗ trợ chờ máy, hủy, gia hạn và lưu biên nhận render tại desktop. | Tiếp tục nhiệm vụ tự động sau khi nhận kết quả. |
| 6 | Sao chép có xác nhận cho file đơn lẻ, giữ bản gốc và chat ở nơi cũ. | Chuyển quyền sở hữu kèm kiểm tra SHA-256, chuyển tham chiếu, khôi phục khi gián đoạn và hỗ trợ bundle. |

Bản thử không tự di chuyển file cũ. Một thư mục nhập bị gián đoạn có thể để lại thư mục tạm ẩn. Người dùng vẫn cần sao lưu file trên máy. Các tiêu chí nghiệm thu bên dưới là mục tiêu cho toàn bộ kế hoạch.

## 1. Quy tắc lưu file

Mỗi mục có một nơi lưu chính. Server giữ cây thư mục logic, chat, nhiệm vụ và tham chiếu Result. Mỗi Space mới có thể liên kết một thư mục trên một máy sở hữu trong V1. Máy khác vẫn làm việc với phần server và thấy vị trí các mục trên máy sở hữu.

| Loại nội dung mới | Mặc định | Ví dụ |
| --- | --- | --- |
| Văn bản độc lập dùng để suy nghĩ và cộng tác | Server | Markdown, ghi chú, brief, kịch bản, nghiên cứu, văn bản thuần |
| Kiến thức dùng chung | Server | Memory, Knowledge, hướng dẫn, chat và lịch sử quyết định |
| File công việc, dữ liệu cá nhân hoặc chưa xác định | Máy client | PDF, Word, Excel, slide, CSV, ZIP, định dạng lạ |
| Dự án và tài nguyên sáng tạo | Máy client | Canvas, thiết kế, ảnh, song, audio, timeline, footage, bản render |
| Kho mã và cấu hình dự án | Máy client | Git, mã nguồn, README, file cấu hình, script |

**Quyết định theo thứ tự** gồm vị trí đã lưu của mục hiện có, ràng buộc của dự án, lựa chọn rõ ràng của người dùng cho mục mới, mặc định của thư mục, rồi mới đến loại nội dung. Đổi đuôi file không tự chuyển nơi lưu. Một thư mục logic bình thường có thể chứa cả hai loại. Thư mục được ghim vào một thiết bị, repo và bundle được xử lý nguyên khối. Muốn tách một tài liệu ra khỏi dự án, người dùng tạo bản sao rõ ràng.

- File tạo mới độc lập theo bảng trên. Với file có sẵn trên máy, **Link** giữ nguyên tại chỗ. **Import** cho xem trước số file và dung lượng sẽ lên server, kể cả văn bản. Mặc định giữ thư mục nhập nguyên khối trên máy. Không suy diễn quyền upload từ đuôi file.
- `Design.canvas/Frames/Title.svg` thuộc Canvas. `README.md` trong repo thuộc repo. `Interview.rdvideo` và media phụ thuộc nằm cùng máy. Một ghi chú Markdown độc lập có thể tham chiếu các mục đó bằng ID.
- Nếu chưa gắn máy, hiển thị **Chọn thư mục trên máy này** cho thao tác cần local. Không chuyển ngầm sang server. Khi server và desktop cùng máy, vẫn tách quyền sở hữu để Move data không mang theo thư mục local.
- V1 chưa có **Keep on both**, đồng bộ hai chiều, sao lưu local tự động hoặc render trên server. File chỉ lưu trên máy cần được người dùng sao lưu riêng.

## 2. Thiết kế cần chốt trước khi viết code

[SpaceStore](../../crates/server/src/spaces/store.rs) đang kiểm tra file trên đĩa server khi mở. [Schema hiện tại](../../crates/common/migrations/20261206150000_folder_spaces.sql) gắn `space_files` với conversation và mission. [Luồng chạy bot](../../crates/server/src/spaces/turns.rs) ghim mission vào thư mục server. Vì vậy, tạo danh mục riêng cho các mục trong cây và chỉ tạo chat khi người dùng mở file.

| Thành phần đề xuất | Trách nhiệm |
| --- | --- |
| `space_entries` trên server | ID ổn định, Space, thư mục cha, tên, loại, nơi lưu, ID liên kết máy, phiên bản nội dung, kích thước, thời điểm cập nhật và dấu xóa. Đường dẫn hiển thị được suy ra từ cây. |
| Liên kết thiết bị | Server giữ ID liên kết và tên máy. Desktop giữ đường dẫn tuyệt đối, định danh thư mục và quyền tại máy, phân biệt theo server và Space. Tái sử dụng thiết bị đã ghép cặp. |
| Chat và Result | Liên kết ID mục với `space_files` và Result theo migration bổ sung. Giữ ID chat, mission, lịch sử và đường dẫn cũ trong giai đoạn chuyển tiếp. Các bản đã công bố tiếp tục trỏ đúng revision. |
| Module truy cập file | Một nơi xử lý liệt kê, mở, đọc, ghi, đổi tên, chuyển, đưa vào thùng rác và kiểm tra quyền. Adapter server dùng [safe_fs](../../crates/server/src/spaces/safe_fs.rs). Adapter desktop chỉ chạy bên trong thư mục đã cấp. |
| Công việc trên máy | Server lưu yêu cầu có ID, máy đích, Space, mục, revision đầu vào, hành động, hạn, trạng thái và kết quả. Desktop giữ nhật ký cục bộ để gửi lại kết quả sau mất mạng. |

**Các quy tắc dùng chung**

1. Danh mục phản ánh tình trạng gần nhất. Thiết bị lưu file quyết định byte và phiên bản thực. Đọc từ bản ghi cũ không được coi là đã đọc nội dung. Ghi phải kèm revision đã đọc và kiểm tra lại tại nơi ghi. Hai lần sửa cạnh tranh phải báo xung đột.
2. Khi kết nối, desktop gửi danh sách thay đổi theo số thứ tự. Nếu mất sự kiện, quét đối chiếu lại. Chỉ xác nhận xóa sau khi quét thành công. Mất mạng, mất quyền hoặc ổ ngoài bị tháo không đồng nghĩa với xóa file. Theo dõi cả thay đổi ngoài app ở server do Git hoặc `bash` thực hiện.
3. Đổi tên bằng app giữ ID. Ngoài app chỉ ghép lại khi đủ bằng chứng về danh tính file. Trùng tên giữa hai nơi lưu, khác biệt chữ hoa/thường hoặc chuẩn Unicode phải được xử lý trước khi ghi. Không ghi đè ngầm. Một mục local bị xóa không được tự mở file server trùng tên.
4. Chỉ chia sẻ metadata đã công bố khi liên kết. Loại trừ file bí mật, đường dẫn hệ thống, symlink thoát thư mục, cache và thư mục phụ thuộc. Bot có thể đọc văn bản tối đa 32 KiB vào cuộc trò chuyện và render tại chỗ mà không hỏi thêm. Không tự gửi media cho model. Nhật ký, trace, Result, Memory và bản sao lưu cũng phải tuân theo quyền này.
5. Giữ riêng tham chiếu file đang làm và bản bàn giao bất biến. Result trỏ file local hiển thị máy sở hữu và trạng thái. Nếu muốn công bố bản có thể tải trên server, người dùng chọn rõ nội dung và phiên bản được gửi.

## 3. Trình tự triển khai

Mỗi mốc là một nhóm thay đổi có thể kiểm thử độc lập. Bật bằng cờ tính năng theo Space. Mốc 1–3 là bản thử đầu tiên. Mốc 4–6 hoàn tất V1.

### Mốc 1 · Danh mục và tương thích

- Thêm migration và module phân giải mục trong `crates/server/src/spaces/`. Tách chính sách chọn nơi lưu khỏi [phân loại editor](../../crates/server/src/spaces/kinds.rs). Viết bảng test cho từng loại và ngoại lệ ở mục 1.
- Lập chỉ mục theo nhu cầu cho Space cũ. Giữ nguyên tất cả byte, đường dẫn và vị trí server, kể cả thư mục linked hiện có. Giữ đường đọc theo path cho desktop cũ. Chặn thao tác cũ có thể che khuất hoặc ghi đè mục local. Chỉ bật Hybrid khi hai phía hỗ trợ.
- Ngay trong migration, phân loại bảng cho [Move data](../../crates/server/src/state_transfer/classify.rs). Mang theo danh mục và tham chiếu, loại quyền thiết bị, hàng đợi chờ, phiên kết nối và đường dẫn tuyệt đối local. Sau chuyển server, mục local ở trạng thái **Cần liên kết lại**. Không tự gắn máy chỉ vì tên trùng.

**Nghiệm thu** — nâng cấp hai lần trên fixture managed và linked không sinh mục trùng. Chat, Result và mission cũ mở đúng. Move, Merge, Replace và Undo qua được kiểm tra schema, giữ bản đích và không cấp quyền sang máy mới.

### Mốc 2 · Một cây thư mục, hai nơi lưu

- Thêm liên kết từ desktop tại [Spaces](../../crates/desktop/src/views/spaces/mod.rs). Hiển thị thư mục được cấp, metadata sẽ chia sẻ và cách ngắt liên kết. Desktop chủ động kết nối ra server bằng phiên đã xác thực.
- Thêm thao tác xem cây, mở và đọc tại máy sở hữu trước. Dùng một biểu tượng nhỏ kèm tooltip **Trên server** hoặc **Trên MacBook**. Chỉ hiện chữ khi cần hành động, ví dụ **MacBook đang offline** hoặc **Liên kết lại**. Theo [quy chuẩn desktop](../../DESIGN_RULES.md).
- Khi máy sở hữu offline, máy khác vẫn thấy tên, phiên bản gần nhất và chat. Tắt thao tác cần byte local, giữ phần server hoạt động. Kiểm tra cửa sổ hẹp và hai giao diện sáng, tối.

**Nghiệm thu** — mở một Space ở hai máy, tắt máy sở hữu, sửa kịch bản ở máy còn lại rồi kết nối lại. Không mất hàng trong cây, không có bản trùng. Duyệt một file video 10 GiB không upload nội dung, không đọc toàn bộ để tính hash và không tạo chat cho các mục chưa mở.

### Mốc 3 · Tạo và sửa file đúng nơi

- Nối New, Import, Save, Rename, Trash qua module truy cập file. Phân biệt đổi tên logic với chuyển nơi lưu. Ghi file tạm và thay thế an toàn tại nơi sở hữu, giữ nguyên phiên bản khi lỗi.
- Dùng Markdown, một Canvas có nhiều frame và một Song làm ba ca đầu tiên. Chat server có thể thảo luận file local theo metadata, chỉ nạp nội dung đã cho phép. Xóa Space hoặc ngắt liên kết giữ nguyên file gốc.
- Video là nhánh tích hợp sau khi editor có mặt trên nhánh đích. Tái sử dụng kiểm tra timeline và đọc media trực tiếp trên máy. Xử lý đường dẫn nguồn bằng ID tương đối trong project. Kiểm tra phát, sửa, mở lại và xuất MP4 khi server từ xa, không tải lại media qua server.

**Nghiệm thu** — từ cùng một cây, tạo doc trên server và tạo Canvas, Song trên máy. Đổi tên và mở lại vẫn đúng chat. File bị sửa từ ứng dụng khác phải báo xung đột. Kiểm tra dữ liệu đánh dấu riêng trong file local không xuất hiện trên server sau các thao tác thông thường.

### Mốc 4 · Bot thao tác đúng thiết bị

- Dùng `space` cho cây và thao tác theo ID, `read` để lấy nội dung được phép, `bash` cho lệnh có máy đích rõ ràng. Server phân giải ID trước khi chọn nơi chạy. Không phân tích chuỗi shell để đoán máy từ tên file. Gặp đầu vào ở hai nơi, tách công việc và chỉ chuyển phần đã được phép.
- [ClientTask](../../crates/agent/src/tools/computer.rs) hiện có các yêu cầu tương tác giới hạn. Mở rộng bằng hành động cụ thể như đọc đoạn, kiểm tra media, dựng preview, render và Codex trong thư mục đã cấp. [Cầu nối Codex hiện tại](../../crates/desktop/src/client/space_mcp.rs) chỉ đọc Space server. Giữ nguyên giới hạn này. Không mở shell tùy ý trên máy người dùng.
- Kiểm tra quyền ở cả server và desktop theo máy, Space, thư mục, hành động, nguồn yêu cầu và thời hạn. Bot được giao lại không có thêm quyền. Giữ giới hạn hiện có đối với channel và tác vụ nền. Phân biệt quyền xử lý tại chỗ với quyền gửi kết quả ra ngoài.

**Nghiệm thu** — bot đọc brief trên server, xử lý video trên máy và trả trạng thái cùng tham chiếu kết quả. Từ chối sai thiết bị, quyền đã thu hồi, đường dẫn vượt thư mục, lệnh ngoài danh sách và yêu cầu từ channel chưa được phép.

### Mốc 5 · Đợi máy và tiếp tục an toàn

- Lưu trạng thái `waiting_for_device → running → completed`, kèm nhánh hủy, hết hạn, lỗi và cần đối chiếu. Kiểm tra tự động liên kết và phạm vi thao tác. Bot trả luồng chạy về hệ thống khi phải chờ.
- Máy đích nhận việc theo thời hạn, kiểm tra lại quyền và revision. Dùng ID thao tác xuyên suốt, lưu kết quả trước khi báo hoàn thành. Mất phản hồi chỉ gửi lại biên nhận. Nếu không rõ thao tác đã tạo tác dụng hay chưa, đối chiếu file đầu ra hoặc yêu cầu xử lý thủ công. Không tự chạy lại thao tác có thể ghi trùng.
- Hiển thị **Đang chờ MacBook** và **Hủy** trong chat. Không đánh thức mọi bot khi kết nối lại. Chỉ tiếp tục nhiệm vụ còn hợp lệ. Hủy hoặc thu hồi liên kết ngăn tác vụ cũ ghi kết quả sau khi kết nối lại.

**Nghiệm thu** — tắt máy giữa lúc render, khởi động lại server, gửi cùng yêu cầu hai lần và làm mất phản hồi hoàn tất. Chỉ một đầu ra được công nhận. Đổi file nguồn trong thời gian chờ khiến bản dựng cũ dừng lại.

### Mốc 6 · Đổi nơi lưu và phát hành

- Đưa **Keep on this computer** và **Move to server** vào menu file hoặc thư mục. Xem trước dung lượng, phụ thuộc, nơi đến và điều kiện quyền. Chặn di chuyển một phần dự án. Với thư mục linked bên ngoài, giữ nguyên nguồn và yêu cầu thao tác nhập rõ ràng.
- Ghi nhật ký thao tác, khóa theo revision, sao chép theo phần vào vùng tạm, kiểm kích thước và SHA-256, xác nhận đích, đổi tham chiếu rồi mới chuyển bản cũ được quản lý vào thùng rác. Nếu lỗi, giữ ít nhất một bản dùng được. Vượt giới hạn upload hiện tại thì báo trước và giữ nguồn. Hỗ trợ nối lại file lớn trước khi cho phép chuyển video vượt giới hạn.
- Phát hành thử trên Space mới, sau đó cho Space cũ tự chọn tham gia. Kiểm tra server cũ với desktop mới và ngược lại. Khi tắt tính năng, dừng ghi và nhận việc mới, giữ khả năng xem, xuất và khôi phục liên kết. Không xóa danh mục hay di chuyển file tự động khi hạ phiên bản.

**Nghiệm thu** — ngắt mạng ở mỗi bước chuyển, giả lập hết đĩa, trùng tên và checksum sai. Mở lại đúng bản, chat và Result. Chuyển server với video local 10 GiB không làm gói tăng theo dung lượng video. Kết nối lại cần xác nhận đúng thiết bị và thư mục.

## 4. Điều kiện phát hành

- Dùng hai server tạm và hai desktop giả lập, kiểm tra cả trường hợp desktop và server cùng host. Ghi số byte qua mạng, thời gian mở cây lần đầu và lần sau, bộ nhớ đỉnh, số lần chạy lại và số lần phát sinh file trùng. Tách số liệu metadata và nội dung.
- Kiểm tra nội dung local bằng dấu nhận dạng trong fixture tại HTTP, bản ghi chat, log, Result, database và gói Move data đã giải mã trong test. Không chấp nhận byte gốc ngoài phạm vi đã chia sẻ hoặc trường hợp mất file duy nhất.
- Chạy kiểm thử theo từng mốc, `scripts/check.sh` trước khi tích hợp và `scripts/check.sh full` trước khi bật mặc định. Chụp lại các trạng thái online, offline, xung đột và liên kết lại. Cập nhật [kiến trúc](../architecture.md), [thuật ngữ](../glossary.md), [Spaces](../features/spaces.md), [công cụ](../features/tools-and-commands.md) và [Move data](../features/operations.md) theo hành vi thực sự đã phát hành.

**Thứ tự bắt đầu** — viết test nâng cấp Space cũ cùng test vị trí của `Script.md`, `repo/README.md`, `Design.canvas/Title.svg` và `Footage/Interview.mov`. Tiếp theo triển khai danh mục, rồi chứng minh được luồng đọc hai nơi bằng fixture trước khi cấp quyền ghi hoặc chạy tác vụ trên máy.
