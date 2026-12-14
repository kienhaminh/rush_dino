# Kế hoạch trình dựng video cho RushDino

Đề xuất ngày 12/12/2026 trên nhánh `dev` tại `7d9dfd26b`. Đây là kế hoạch sản phẩm và kỹ thuật. [Khảo sát CapCut, lịch sử dựng và thử nghiệm thời gian](capcut-talking-head-study.md) giải thích cơ sở của các ưu tiên.

**Mục tiêu đầu tiên** là thả hai file MOV vào Space, chọn lượt nói đầy đủ hơn bằng cách đọc và nghe cả hai, cắt một lượt thừa, sửa phụ đề tiếng Việt rồi mở lại đúng bản vừa lưu. Người dùng và Dino cùng nhìn một vùng chọn, cùng nghe bản phối và có thể hoàn tác riêng một lần sửa.

Đề xuất thêm **New → Video** trong Spaces. File dựng `*.rdvideo` mở trong cửa sổ file GPUI và có chat của riêng nó. MOV/MP4 là tư liệu. Dự án lưu quyết định dựng và tham chiếu đến tư liệu, giữ nguyên byte gốc. Ưu tiên máy Mac chạy server cục bộ trước. Thiết kế API để sau đó có thể dùng server từ xa và desktop Windows. Đây là lựa chọn đề xuất, chưa có loại file này trong phiên bản hiện tại.

## Những việc cần làm từ cửa sổ dựng

| Khi người dùng muốn | Thao tác trên giao diện | Dino được phép làm trong phạm vi đó |
| --- | --- | --- |
| “Dựng hai source này như mọi lần” | Chọn thứ tự nguồn, ngôn ngữ và preset. Mở bảng các đoạn đề xuất bỏ. | Đọc toàn bộ lời gốc, đối chiếu lượt nói xa nhau, dựng thử và đưa ra thay đổi theo nhóm. |
| “Giữ phần giải thích, bỏ lượt nói trước” | Chọn câu trên bản dựng, mở **So lượt nói**, phát A/B rồi chọn **Dùng lượt này**. | Nêu khác biệt, giữ mệnh đề riêng và câu dẫn, thay khoảng nguồn đã chọn. |
| “Đoạn này bị cụt” | Chọn vạch nối, nghe lặp hai phía, nới mép trái hoặc phải 1 hay 3 frame. | Chỉ sửa mép được chọn và phần liên kết. Cho nghe trước và sau ở tốc độ dựng. |
| “Tôi vừa tạo lại phụ đề” | Bật **Chỉ phụ đề**, xem khác biệt từ và cách ngắt câu, áp lại style. | Chỉ tạo, sửa, tách, gộp và căn cue. Từ chối lệnh đổi clip, tốc độ, title, overlay, màu hoặc tiếng. |
| “Tôi đã cắt thêm, làm tiếp đi” | Mở bản đang lưu, đánh dấu đoạn khóa, xem đề xuất mới trên bản đó. | Bỏ đề xuất hết hạn, đọc lại vùng liên quan và tạo bản so sánh mới. |
| “Rút xuống dưới ba phút” | Xem các đoạn có thể bỏ, số giây tiết kiệm và ý nào sẽ mất. | Ưu tiên nói lại, ngập ngừng, phần trùng nghĩa. Nếu vẫn quá dài, giữ phần đã ghim và báo thời lượng tốt nhất. |
| “Rà lại toàn bộ” | Mở danh sách điểm nối và bấm vào mỗi mốc để phát lại. | Kiểm tra và báo cáo. Chỉ áp dụng thay đổi nếu người dùng yêu cầu sửa. |

## Bố cục đề xuất

```text
Space / Video giới thiệu                 Đã lưu    Hoàn tác   Làm lại    Xuất
──────────────────────────────────────────────────────────────────────────────
Tư liệu   Lời thoại   Phụ đề    │  Nguồn   Bản dựng   A/B  │  Thuộc tính   Dino
                               │                          │
Tìm câu hoặc tên riêng          │      ┌───────────┐       │  Đang chọn
Nguồn / Đang dùng / Đã bỏ       │      │  Tiêu đề  │       │  00:27,43 – 00:29,17
                               │      │           │       │  Hai lượt nói
00:26   Câu dẫn                │      │ Khung 9:16│       │  Một ý khác nhau
00:27   Đoạn đang chọn         │      │           │       │
00:29   Phần giải thích        │      │  Phụ đề   │       │  Giữ ý này
                               │      └───────────┘       │  So lượt nói
                               │       ◀  Phát  ▶         │  Hỏi Dino về đoạn này
──────────────────────────────────────────────────────────────────────────────
Tách   Cắt theo lời   Liên kết   Bắt dính     00:28,400 / 02:38,000      −  +
Tiêu đề      │
Lớp phủ      │       ├────────────── Ảnh minh họa ───────────────┤
Phụ đề       │ ──────┤        Một cụm chữ      ├──── Cụm sau ──┤
Hình chính   │ ────────────────┤      B       ├───── C ─────┤       D
Tiếng gốc    │ ∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿┆∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿∿
```

- **Trái.** Lời thoại giữ được cả đoạn đã bỏ. Chọn chữ để nghe chính xác khoảng đó. Nút **Sửa chữ** chỉ sửa cách hiển thị. **Cắt theo lời** cho xem phần hình và tiếng sẽ mất cùng tổng thời lượng mới. Không gán Delete trong ô nhập chữ cho thao tác cắt video.
- **Giữa.** Nguồn và Bản dựng dùng nhãn thời gian riêng. Khi phát A/B giữ cùng ngữ cảnh trước và sau. Cho bật vùng an toàn, tắt lớp chữ, phóng khung để kiểm tra phụ đề dài. Đồng hồ phát thực tế tách khỏi tốc độ clip đã lưu.
- **Phải.** Thuộc tính đổi theo vùng chọn. Dino dùng panel chat file hiện có, hiển thị phạm vi, lý do giữ/bỏ, nút phát, áp dụng từng thay đổi hoặc cả nhóm và hoàn tác. Đặt thao tác nghe một điểm nối ngay cạnh đề xuất.
- **Dưới.** Kéo mép, tách tại con trỏ, kéo đổi vị trí, kéo ảnh phủ, khóa, ẩn, tắt tiếng, chỉnh gain và xem waveform. Khép khoảng trống trên track chính, liên kết lớp và bắt dính khi kéo là ba công tắc riêng. Phím Space phát/dừng, mũi tên dịch từng frame, Cmd/Ctrl+B tách, Cmd/Ctrl+Z hoàn tác khi vùng dựng có focus.
- **Cửa sổ nhỏ.** Từ bố cục mặc định 1280 × 800 xuống 860 × 520, thu panel phải thành ngăn mở theo nhu cầu, chuyển danh sách lời sang tab và giữ player cùng timeline. Dùng màu trạng thái xanh, nút trung tính, đường chia `hair` và mỗi vùng một thanh cuộn theo [quy tắc giao diện](../../DESIGN_RULES.md). Kiểm cả hai theme.

## Thứ tự triển khai

| Mốc | Bàn giao để dùng thử | Điều kiện qua mốc |
| --- | --- | --- |
| 0 · Phát và tua | Thử trình phát GPUI với MOV từ điện thoại, MP4, file xoay dọc, video có tốc độ khung hình biến đổi và nguồn thiếu tiếng. Tạo bản nhẹ để tua và waveform theo nền. | Tua tới khung đã biết, đổi vị trí liên tục không hiện frame cũ. Đo độ trễ, RAM và độ lệch tiếng trên máy đích. Xác định bộ giải mã, xuất file, font và cách đóng gói trước khi xây giao diện đầy đủ. |
| 1 · Bản dựng lưu được | New → Video, nhập hai nguồn, phát, tách, nới mép, xóa khép khoảng trống, sắp xếp, tốc độ 1,3×, nhập SRT/VTT, sửa chữ, hoàn tác và xuất thử MP4. | Dùng được từ đầu tới cuối không cần mô hình. Đóng cửa sổ và mở lại giữ thứ tự, thời lượng, chữ và cùng chat. Mất file có thể tìm lại đúng nguồn. |
| 2 · Dựng theo lời | Lưu lời gốc theo nguồn, nhận dạng tiếng Việt khi thiếu lời, đánh dấu ý phải giữ, so A/B, xem lại phần bị bỏ, đề xuất từ Dino và kiểm tra phiên bản. | Phát hiện hai lượt cách xa nhau có tên riêng trái ngược, chọn đúng lượt, lấy lại câu dẫn mà không mất thay đổi tay. Không cắt tự động khi chưa đọc đủ nguồn. |
| 3 · Hoàn thiện video nói | Phụ đề một dòng, style, tiêu đề, lớp ảnh/video, liên kết, khóa, fade, khử ồn, màu cơ bản, kiểm điểm nối theo ngữ cảnh và MP4/SRT hoàn chỉnh. | Đạt các ca kiểm thử bên dưới, đặc biệt mốc 28,4 giây trên ví dụ 63 clip. Bản xem của bot và người có cùng lớp hiện, âm thanh và chữ. Đây là mốc thay được quy trình dựng chính. |
| 4 · Mở rộng | Mix/Blur trước, sau đó fade đen và Wave tương đương nếu cần. Điều chỉnh khuôn mặt, keyframe, âm thanh bổ sung, đọc dự án cũ, tối ưu máy từ xa và kiểm bản phát hành Windows. | Hiển thị rõ hiệu ứng chưa hỗ trợ. Duyệt hình và âm thanh thật trước khi nhận tương đương. Đo chi phí lưu, sao lưu và phục hồi trên video lớn. |

Không đưa kho template, mạng xã hội, đồng bộ tài khoản, avatar, tạo video từ prompt hoặc bộ hiệu ứng đại trà vào các mốc đầu. Việc xuất ra ngoài máy hay đăng lên nền tảng là lệnh riêng.

## Quy tắc dựng và kiểm tra

1. **Chọn đúng bản.** Phân biệt tên gần giống, nhiều nguồn và đoạn vừa bổ sung. Giữ riêng lời gốc, chữ đã sửa, từng cụm phụ đề có thời gian hiển thị (cue) và phiên bản đang xem. Khi có sẵn phụ đề, dùng lại trước. SRT/VTT chỉ có mốc cụm thì ghi rõ độ chính xác. Không nội suy thời gian từng từ rồi coi là đã đo.
2. **Chọn lượt nói.** Đọc đủ các trang ở cùng phiên bản. Nhóm cả những câu diễn đạt khác nhau, so tên, số, phủ định, ví dụ và điều kiện riêng. Ưu tiên lượt sau đầy đủ, giữ câu dẫn, so sánh, phản hồi, lưu ý và lời kêu gọi. Nếu lượt đầu có chi tiết riêng, đưa ra phương án ghép hoặc giữ cả hai. Từ đệm và ngắt ngắn chỉ là dấu hiệu cần xem.
3. **Cắt và căn.** Chọn tốc độ trước khi căn chữ. Lưu liên kết về lời gốc để phục hồi đoạn đã mất. Nếu phụ đề vừa tạo lại, so với phần người dùng sửa tay và cho giữ từng sửa đổi. Phân đoạn theo cụm nghĩa, tránh tách “ứng dụng” hoặc “trợ lí AI”. Đo chữ sau khi tạo hình glyph với dấu tiếng Việt, viền và kích thước khung xuất.
4. **Rà điểm nối.** Phát mặc định hai giây hai bên, có thể mở rộng tới trọn câu. Xem phần dư ở mép nguồn, khoảng yên, âm tiết, nhịp sang câu, chữ trước/sau và lớp minh họa. Khi rà toàn bộ, lấy các cửa sổ chồng nhau bao phủ cả đầu và cuối, ghi lại khoảng chưa xem. Sau một lần sửa, đánh dấu bằng chứng cũ ở vùng ảnh hưởng hết hiệu lực.
5. **Lưu rồi kiểm lại.** Ghi một nhóm thao tác thành một lần hoàn tác. Đọc lại đúng phiên bản và kiểm tra cả hai phía thay đổi. Báo mốc thời gian, phạm vi đã nghe, đã xem, chỉ đo hay chưa kiểm. Xuất khi được yêu cầu, hiển thị đường dẫn, thời lượng, kích thước file và quyền hủy tác vụ.

### Preset nói trước máy quay

Ưu tiên lựa chọn mới nhất của người dùng và giá trị đang có trên từng lớp. Preset là điểm bắt đầu cho lần dựng mới.

| Nhóm | Giá trị đề xuất |
| --- | --- |
| Nhịp và khung | Clip chính 1,3×, giữ cao độ. Gợi ý 9:16 cho video dọc, giữ lựa chọn khác của dự án. Không giới hạn cứng ba phút. |
| Phụ đề | Phudu Bold, tham chiếu cỡ 8 của CapCut, vàng `#FFD900` viền tối, một dòng khi có thể. Chọn font được phép dùng, báo khi thiếu, hiệu chỉnh theo chiều rộng chữ thật. |
| Mở đầu | Lời người dùng cung cấp hoặc tựa hấp dẫn sát lời nói, Phudu Bold tham chiếu cỡ 12, đen trên nền trắng bo góc, phía trên người nói. |
| Thoại | Khử ồn bật khi có bộ xử lý phù hợp. Giữ gain, tắt mặc định chuẩn hóa âm lượng, tăng cường giọng và dịch. Fade 100 ms mỗi đầu, rút ngắn ở chỗ làm hụt tiếng hoặc clip quá ngắn. |
| Màu và da | Exposure −5, Saturation −5, Contrast +5 là mốc đối chiếu bằng mắt. Retouch tham chiếu Smooth 40, Clear 20, Whitening / White teeth / Clear blemishes / Sparkly Skin 10, Dewrinkle và Facelift 0. Chỉ lưu thành preset hoạt động sau khi so cùng frame và nhiều cảnh. |
| Minh họa | Giữ zoom và lớp phủ sẵn có. Chỉ thêm zoom, B-roll hoặc nhạc khi được yêu cầu. Chuyển cảnh ngắn tại chỗ đổi ý lớn, cho tắt theo đoạn. |

## Tích hợp vào RushDino

[Kiến trúc](../architecture.md) đặt công cụ chuyên môn trong loại file của [Space](../features/spaces.md). [Desktop](../features/desktop-app.md) đang có cửa sổ file riêng và chat theo file. Trên checkout này, `.mov` và `.mp4` rơi vào `Other`, máy cục bộ chỉ trỏ tới file trong trình quản lý file. Chưa thấy timeline dựng video. Có thể dùng lại cách mở editor, truyền vùng chọn và xử lý xung đột của [Song](../../crates/desktop/src/views/file_window/song.rs).

| Chỗ nối trong mã hiện nay | Thay đổi dự kiến |
| --- | --- |
| [Loại file server](../../crates/server/src/spaces/kinds.rs), [loại file desktop](../../crates/desktop/src/models/spaces.rs), [menu New](../../crates/desktop/src/views/spaces/mod.rs) | Thêm loại bản dựng và loại video nguồn riêng, template v1, biểu tượng, bộ lọc Media. Mở MOV/MP4 cho xem và chọn tạo hoặc thêm vào bản dựng. |
| [FileWindow](../../crates/desktop/src/views/file_window/mod.rs), [transport của Song](../../crates/desktop/src/views/file_window/song/transport.rs) | Thêm module `file_window/video` quản lý vùng chọn, player, timeline, panel lời và inspector. Tái sử dụng một cửa sổ mỗi file, dirty state, xung đột khi đóng và chat thu gọn. Dùng vị trí phát từ đồng hồ media thay vì ước tính bằng thời gian đã trôi. |
| [File I/O](../../crates/server/src/spaces/files.rs), [Space store](../../crates/server/src/spaces/store.rs), [routes](../../crates/server/src/routes/spaces.rs), [client](../../crates/desktop/src/client/spaces.rs) | Mở dự án, phân trang lời và đoạn, đọc phần media cần phát, xem trước và áp dụng thay đổi có phiên bản. Kiểm tra đường dẫn qua Space, chỉ giải mã từ file đã kiểm hoặc bản sao tạm do server giữ. |
| [Công cụ Space](../../crates/server/src/agent_tools/spaces.rs), [chat theo file](../../crates/server/src/spaces/store.rs) | Thêm thao tác có kiểu dữ liệu cho video, dùng cùng bộ kiểm tra với UI. Truyền phạm vi chọn, đồng hồ nguồn/dựng và phiên bản bên cạnh nhãn người đọc. |
| [Context Hub](../../crates/server/src/context_hub.rs), [Results](../../crates/server/src/spaces/store.rs) | Ghi MP4 và SRT thành file mới. Khi bàn giao Result, ghim đúng byte đầu ra bằng cơ chế sẵn có và mã thao tác chống ghi lặp. Tách việc lưu nháp, xuất và bàn giao. |

### Dữ liệu và thời gian

- **File dự án.** Đề xuất `format = rushdino.video`, `version = 1`. Manifest gồm khung hình, fps hữu tỉ, nguồn có đường dẫn tương đối và dấu nhận dạng nội dung, track theo vai trò, clip có ID ổn định, cue, title, lớp phủ, preset và tham chiếu transcript gốc. Nguồn phát lại nhiều lần có nhiều ID clip. Lưu transcript dài và lịch sử phiên bản thành khối bất biến có kiểm tra nội dung, ghi khối xong mới đổi manifest. Khi sao chép hay bàn giao cả dự án phải kèm danh mục phụ thuộc. Proxy, waveform và thumbnail là bộ nhớ đệm có thể tạo lại.
- **Hai đồng hồ.** Mọi khoảng là nửa mở `[đầu, cuối)`. Lưu mốc nguồn theo PTS và time base của media, biên dựng theo frame và fps hữu tỉ. Với tốc độ cố định, `nguồn = nguồn_đầu + (dựng − dựng_đầu) × tốc_độ` sau khi đổi cùng đơn vị. Dùng ID clip khi ánh xạ ngược. Chỉ làm tròn ở đầu ra. Số mẫu tiếng của một đoạn là hiệu hai chỉ số mẫu tuyệt đối. Khi tốc độ khung hình nguồn thay đổi, tìm theo PTS đã giải mã.
- **Các lớp.** Tách track chính có tiếng, caption, title, video/ảnh phủ và âm thanh rời. Mỗi lớp có lựa chọn bám lời, bám clip hoặc cố định theo timeline. Đoạn nằm sau vết cắt được dịch theo liên kết. Với đoạn bắc qua vết cắt, chiếu lại hai biên và cho xem khác biệt. Nếu mất điểm neo, đụng lớp khóa hoặc cắt qua chữ chưa xác định được mốc, giữ bản cũ và yêu cầu chọn cách xử lý tại chỗ. Không âm thầm xóa lớp.
- **Giới hạn thực tế.** File CapCut đã khảo sát nặng 2.486.575 byte. Đường đọc văn bản Space cắt ở 1 MiB, bot không thể ghi đè an toàn file lớn hơn ngưỡng này. Đường tải file hiện stream cả file. Dùng API dự án phân trang và thao tác nhỏ, bổ sung đọc theo khoảng cho media đã xác thực. Tận dụng `open_raw` và rào phạm vi thư mục hiện có. Giữ hạn mức nhập 4 GiB mỗi lần, báo trước khi vượt. Với nguồn lớn đã nằm trong thư mục liên kết, dùng tham chiếu tại chỗ.
- **Lưu và phục hồi.** Kiểm cả phiên bản nội dung và `modifiedAt` trước khi ghi. Ghi tạm, kiểm tra tham chiếu rồi thay thế nguyên tử trên nền tảng hỗ trợ, bổ sung cơ chế phục hồi khi crash. Chặn ghi đè bản dựng bằng công cụ text thông thường. Nếu có thay đổi từ bên ngoài, trả 409, cho so khác biệt và tạo lại đề xuất. Hoàn tác có phiên bản riêng, không khôi phục cả file cũ lên trên sửa đổi mới.

### Hợp đồng giữa Dino, editor và bộ dựng

Đề xuất một bộ thao tác dùng chung ở tầng miền. Server kiểm tra quyền, đọc nguồn, xử lý phiên bản và chạy tác vụ nền. Desktop vẽ trạng thái tạm khi kéo rồi gửi một thao tác khi thả. Model chỉ đề xuất thao tác bằng ID và phạm vi.

| Bước | Dữ liệu tối thiểu và quy tắc |
| --- | --- |
| Đọc | `read_timeline`, `read_transcript` nhận phiên bản và con trỏ phân trang. Phân biệt nguồn, bản dựng và phần đã bỏ. Ghi phạm vi đã đọc. |
| So và nghe | `compare_takes`, `inspect_join`, `preview_range` trả mốc hai đồng hồ, ảnh, tiếng, các cue và danh sách lớp thực sự đã dựng. Nếu mô hình không nhận âm thanh, báo rõ và cung cấp nút nghe cho người dùng. |
| Đề xuất | `preview_edit` nhận `baseRevision`, `scope`, danh sách thao tác. Trả thay đổi trước/sau, đoạn bị mất, độ dài mới, lớp ảnh hưởng và cảnh báo. Ví dụ `replace_take`, `trim_edge`, `set_speed`, `split_cue`, `restyle_captions`. |
| Áp dụng | `apply_edit` kiểm lại cùng phiên bản, cùng nội dung đề xuất và mã thao tác duy nhất. Ghi cả nhóm hoặc giữ nguyên. Chế độ chỉ phụ đề được kiểm ở server. Bot chỉ rà khi được nhờ rà, có thể áp dụng trong phạm vi khi đã được giao sửa. |
| Xác nhận | Đọc lại bản đã lưu, phát vùng thay đổi, gắn kết quả kiểm tra với phiên bản và khoảng thời gian. Export chốt một phiên bản, có tiến độ, hủy và thử lại. Không ghi đè nguồn hoặc file xuất có sẵn. |

**Phương án kỹ thuật cần thử trước.** Dùng FFmpeg/ffprobe trên host để đọc metadata, tạo proxy, waveform, trích đoạn nghe và xuất. Dùng một kế hoạch dựng chung cho player, review và export. Thử player macOS dùng đồng hồ audio và khung đã giải mã, phát đoạn dựng tạm ở nơi hiệu ứng chưa chạy thời gian thực. Đo độ trễ tìm frame, chuyển nguồn và lệch tiếng trước khi chọn backend lâu dài. Dùng một bộ định hình chữ cho xem trước và xuất. Kiểm tra thành phần được phép phân phối trước khi đóng gói.

**Giới hạn xử lý.** Job nhận ID nguồn trong Space, giới hạn thời gian và bộ nhớ, nhận tín hiệu hủy, không nhận chuỗi lệnh tự do. Tác vụ cũ trả về sau khi tua hoặc đổi bản phải bị bỏ qua. Server từ xa cần file đã có ở phía server hoặc một bước truyền được người dùng chọn rõ ràng. Không tự chuyển media sang dịch vụ nhận dạng bên ngoài. Có thể dùng phụ đề sẵn, thử ASR cục bộ và chỉ gọi mô hình nghe ở mốc nghi ngờ. Công cụ đọc CapCut về sau chỉ nhập từ bản sao người dùng chọn, báo thành phần không hỗ trợ và không ghi lại vào CapCut.

## Ca nghiệm thu trước khi dùng thay quy trình hiện tại

| Ca | Kết quả phải quan sát được |
| --- | --- |
| Hai video cùng tên ở hai thư mục, nguồn sau bị di chuyển | Không nhầm nguồn. Tìm lại bằng kiểm tra nội dung. Mở lại dự án giữ đúng chat, thứ tự và lời đã sửa. |
| Hai lượt cách nhau nhiều phút, lượt sau bỏ một tên nhưng lượt đầu có ví dụ riêng | Dino nêu khác biệt, giữ được ví dụ và phát đúng lượt đã chọn. Đọc thiếu một trang không được báo đã rà toàn bộ. |
| Nới cuối clip thêm 3 frame ở 30 fps, tốc độ 1,3× | Bản dựng tăng 100 ms, phần nguồn cần thêm 130 ms nếu còn đủ. Xem trước các lớp dịch chuyển. Hủy trả nguyên trạng. |
| Nối ở 28,400 giây, cue 27,433–29,167 và ảnh 27,433–33,000 | Qua điểm nối vẫn còn chữ và ảnh. Nếu kéo mép làm thay đổi neo đã khóa, báo rõ lớp nào bị ảnh hưởng trước khi ghi. |
| Tạo lại phụ đề, sửa tên và tách câu tiếng Việt | So sánh dữ liệu trước/sau cho thấy chỉ cue và style phụ đề thay đổi. Hình, tiếng, tốc độ, tiêu đề, lớp phủ và thời lượng giữ nguyên. Xem được dòng rộng nhất ở khung xuất. |
| Người dùng đổi lớp phủ sau khi bot xem trước, mạng gửi trùng, hoặc ứng dụng bị tắt giữa lúc lưu | Bản cũ bị từ chối, gửi lại cùng mã chỉ áp dụng một lần, mở lại không có trạng thái dở dang. Hoàn tác màu giữ các chỉnh sửa chữ về sau. |
| 63 clip, 147 cue, 3 đoạn minh họa trên một track, 62 điểm nối, 30 fps | Kiểm đủ 4.740 frame cho bản 158 giây. Đối chiếu tiếng và hình từng đoạn bằng mốc kiểm thử, sai lệch mục tiêu không quá một frame. Nghe lại trên giọng thật ở đầu, cuối, điểm đáng ngờ và sau khi mở lại. |
| Lỗi thiếu font, thiếu codec, mất mạng, hết đĩa, hủy xuất | Có trạng thái và cách thử lại, không báo xuất thành công, file tạm được thu hồi, bản đã lưu và nguồn còn nguyên. |

Khi triển khai, thêm test miền cho ánh xạ thời gian, test tích hợp API trên Space dùng một lần, test editor bằng `capture_ui` cùng thao tác thật trên hai kích thước. Có thể bắt đầu bằng [kịch bản tám giây](examples/space-library/ra-mat/kich-ban.md) và [VTT có sẵn](examples/space-library/ra-mat/gioi-thieu.vi.vtt). Cập nhật [Spaces](../features/spaces.md), [Desktop](../features/desktop-app.md), [thuật ngữ](../glossary.md) và quy tắc công cụ cùng từng thay đổi đã chạy được. Chạy Cargo desktop trong `crates/desktop/` và `scripts/check.sh` tại gốc.
