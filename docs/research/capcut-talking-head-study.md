# Dựng video nói trước máy quay trong CapCut Desktop

Nghiên cứu ngày 12/12/2026 cho [kế hoạch trình dựng video RushDino](video-editor-implementation-plan.md). Mục tiêu là dựng được một video tiếng Việt từ nhiều lượt nói, rồi để người và bot tiếp tục sửa cùng một bản. Phạm vi khảo sát gồm bản cài macOS, một dự án có hai bản sao lưu, công cụ CapCut Local MCP và lịch sử dựng do người dùng chỉ định.

**Phát hiện quan trọng nhất** là cần giữ riêng lời gốc và bản dựng. Trong mẫu đã kiểm tra, toàn bộ 280 cụm phụ đề ở bản sớm có mốc từng từ. Cả 147 cụm trên bản hiện tại đều đã mất các mốc ấy. Nếu bot chỉ đọc chữ đang hiển thị, nó không thể kiểm tra chắc chắn câu nào đã bị cắt, người nói đã sửa ý gì hoặc cần lấy lại bao nhiêu tiếng ở hai đầu.

## Những lần người dựng phải can thiệp

Đã đọc 194 lượt của cuộc trò chuyện được chỉ định, gồm 20 trang và 12 phần tiếp theo của các lượt dài. 191 lượt có lời người dùng sau khi bỏ phần đính kèm và biểu mẫu trả lời. Đếm mỗi lượt tối đa một lần trong một nhóm, các nhóm có thể trùng nhau. Đây là tần suất nhắc trong chat. Một câu ngắn yêu cầu dựng tiếp thường ngầm bao gồm cả quy trình.

| Dấu hiệu trong lời người dùng | Lượt | Hành động cần đặt ngay trong cửa sổ dựng |
| --- | ---: | --- |
| “phụ đề”, “caption” hoặc “subtitle” | 34 | Sửa chữ, tách cụm, áp lại kiểu chữ, xem dòng rộng nhất, thay riêng bộ phụ đề |
| “nói lại”, “lặp”, “trọn ý”, “đầy đủ ý”, “so sánh”, “giải thích” và biến thể thiếu dấu của “thích” | 17 | So sánh cả lượt nói ở xa nhau, ghim phần giải thích và đổi lượt ngay tại chỗ |
| “điểm nối”, “chỗ nối”, “chuyển câu”, “hụt chữ”, “cắt gấp”, “cắt cụt” hoặc “cụt ý” | 16 | Nghe vòng qua mối nối, nới mép theo khung hình, xem lại phụ đề hai bên |
| “3 phút” hoặc cách viết bằng dấu nháy | 5 | Cho đặt mục tiêu thời lượng từng lần, hiển thị phần phải bỏ và thời gian tiết kiệm |

### Sáu tình huống dùng để đánh giá sản phẩm

| Tình huống được ghi nhận trong chat | Cách xử lý mong muốn |
| --- | --- |
| Bản nói đầu nhắc một nền tảng, bản sau đã bỏ tên đó. Dựng nhầm lượt khiến nội dung sai dù câu vẫn trôi chảy. | Cho nghe từng bản, tô phần khác biệt về tên riêng và phủ định. Thay cả lượt, kiểm tra hai đầu nối. Xóa chữ trên phụ đề không giải quyết được tiếng gốc. |
| Đoạn giải thích cho người mới ở khoảng 10–25 giây bị bỏ. Bản sửa được báo cáo đã lấy lại 13,6 giây lời, giữ lớp minh họa. | Từ vị trí trên bản dựng mở ngữ cảnh nguồn, kể cả phần bị bỏ. Cho chèn lại và xem vị trí mới của hình phủ trước khi lưu. |
| Một đoạn được quay thêm để bổ sung lập luận. Có video cần giữ lời kêu gọi cuối, ví dụ và phản hồi trên mạng. | Kéo cả đoạn sang vị trí phù hợp, di chuyển các lớp đã liên kết. Cho đánh dấu “Giữ ý này” trước khi rút gọn. |
| Phụ đề vừa tạo lại chứa tên kỹ thuật sai. Một lượt sửa trong chat đi từ 121 thành 145 cụm, cùng tổng thời lượng. | Tách quyền sửa chữ khỏi quyền cắt hình và tiếng. Giữ từ ghép cùng nhau, đo chiều rộng bằng font thật. |
| Sau khi bot kiểm tra, người dùng vẫn nghe tiếng lấy đà hoặc câu bị nối gấp. | Lưu ba loại bằng chứng riêng cho đo tín hiệu, nghe tiếng và xem bản phối. Có nút phát lại đúng đoạn đã đánh dấu. |
| Người dựng sửa timeline trong lúc bot làm việc, hoặc muốn hoàn tác riêng màu. | So phiên bản khi áp dụng. Chỉ đảo phần đã chọn nếu chưa có thay đổi mới chồng lên nó. |

Những lựa chọn thay đổi theo thời gian cần được phản ánh trong mặc định. Người dùng từng muốn zoom mạnh và thêm B-roll, sau đó bỏ zoom tự động và chỉ cần chuyển cảnh ở chỗ đổi ý lớn. Mốc ba phút từng là mục tiêu, về sau người dùng chấp nhận dài hơn để giữ so sánh và phản hồi. Khi có yêu cầu rút ngắn, đưa các phương án có chi phí nội dung cụ thể.

## Bản cài CapCut trên máy

Gọi MCP stdio của Reverse Engineer Anything 6.9.0 bằng `rea mcp` trong thư mục tạm. Chỉ đọc gói ứng dụng và cấu trúc dự án. Không khởi chạy trình dựng, không ghi draft, không gửi media đi và không dùng mã hoặc tài nguyên của CapCut cho RushDino.

| Phép kiểm | Quan sát | Giới hạn suy luận |
| --- | --- | --- |
| `inspect_desktop_application`, `open_bundle_resources`, `inspect_plist` | CapCut 9.9.0, build 301, `com.lemon.lvoverseas`. Lượt quét thư mục xem xét 6.590 mục. | Lượt quét nhanh chỉ đọc một phần header. |
| `open_binary` trên gói ứng dụng, `inspect_artifact` | 4.877 file, 1.543 thư mục con và 171 liên kết. Kiểm kê báo hoàn tất cho các mục của gói. | Có tài nguyên trong bộ cài chưa chứng minh tài khoản hoặc khu vực đang sử dụng được. |
| `inspect_macho` trên chương trình chính, lát arm64 | 78 phụ thuộc gồm Qt Quick/QML, AVFoundation, CoreMedia, Metal, `libvideoeditor`, `libspeechsdk` và các thư viện FFmpeg. | Đây là bằng chứng liên kết tĩnh. Không xác nhận bộ giải mã nào đang chạy hoặc ASR chạy ở đâu. |
| `open_binary` và `inspect_macho` trên `libvideoeditor.dylib` | Có `libavformat`, `libavcodec`, `libavfilter`, `libswresample`, `libswscale`, thư viện xử lý tiếng nói và đồ họa. | Không có căn cứ để suy ra công thức màu, thuật toán khử ồn hay cách dựng nội bộ từ tên thư viện. |

Có thể kiểm tra lại các trạng thái dưới đây trong `Contents/Resources/po/en.po` của bản cài. Các khóa tài nguyên cho thấy những trường hợp giao diện phải xử lý. Chưa thử trực tiếp các nút trên phiên bản này.

| Nhóm khóa | Điều đáng học cho RushDino |
| --- | --- |
| `pc_text_cut_*` gồm `mode_lock_cant_change`, `the_captions_will_be_same` và `transcription_stopped_because_video_updated` | Tách thao tác sửa lời và cắt đoạn. Khi cắt theo lời, track chính khép khoảng trống, phụ đề đi cùng hình. Kết quả nhận dạng đang chạy có thể hết hiệu lực khi timeline đổi. |
| `pc_caption_menu_auto_mark_redundant`, `pc_caption_menu_delete_redundant`, `pc_caption_menu_search_no` | Đánh dấu và xóa là hai bước khác nhau. Tách chế độ rà từ đệm khỏi tìm và thay chữ, hiển thị phạm vi chịu tác động. |
| `pc_caption_menu_drag_support_format`, `pc_subtitle_split` | Tài nguyên đề cập SRT, LRC, ASS và tách câu. Ưu tiên SRT cùng VTT đã có mẫu trong RushDino. |
| `pc_linkage_switch`, `pc_open_the_main_rail_magnet`, `pc_rail_locked_cannot_close_magnetic_suction` | Khép khoảng trống trên track chính, liên kết lớp khác và khóa track là ba trạng thái riêng. |

[Tài liệu CapCut về chỉnh sửa theo lời](https://www.capcut.com/tools/video-transcript-editing) mô tả đồng bộ nội dung chữ. [Hướng dẫn xử lý từ đệm](https://www.capcut.com/resource/tools-for-removing-filler-words-what-one-click-remove-actually-cuts-in-capcut) phân biệt các lối vào trên Desktop và web. Ví dụ xóa theo nhóm trên web không đủ để kết luận Desktop có cùng hành vi hoàn tác. [Hướng dẫn tìm trong lời thoại](https://www.capcut.com/resource/find-video-moments-by-searching-a-transcript) mô tả tìm và nhảy tới vị trí trên Desktop.

## Đối chiếu ba bản lưu của cùng một dự án

CapCut Local MCP trả về hai bản sao và một bản hiện tại qua `list_review_sources`. Đối chiếu `read_project`, `inspect_joins` và dữ liệu các đoạn đang hoạt động trong `draft_info.json`. Bản ở thư mục gốc trùng từng byte với bản trong thư mục timeline duy nhất. Ba bản dùng chung nguồn chính theo đường dẫn. Chưa xác minh byte video gốc. Các con số dưới đây là cấu trúc đã lưu, không phải kết quả nghe hoặc xem lại.

| Bản | Thời lượng | Clip chính | Phụ đề có mốc từ / tổng | Tiêu đề | Đoạn phủ |
| --- | ---: | ---: | ---: | ---: | ---: |
| Sao lưu sớm, một đoạn dài | 12:26,467 | 1 | 280 / 280 | 0 | 0 |
| Sao lưu khi đang dựng | 03:05,800 | 54 | 0 / 157 | 1 | 0 |
| Đang lưu | 02:38,000 | 63 | 0 / 147 | 1 | 3 |

Bản trung gian khớp số phụ đề và 53 điểm nối đã báo trong chat. Không có đủ căn cứ để coi nó là đúng phiên bản cuối của lần dựng đó. Bản hiện tại ngắn hơn 27,8 giây, còn 50 ID clip chính trùng với bản trung gian. Không suy ra ai đã chỉnh hoặc thời điểm mất mốc từ. Không thể dùng tên dự án hay ID đoạn đơn lẻ để quyết định bản nào cần ghi.

- **Thời gian.** Khung dọc 1080 × 1920, 30 fps. Cả 63 đoạn chính đều 1,3× và nối liền. Đoạn đầu lấy khoảng 50,630–55,310 giây nguồn cho 0–3,600 giây dựng. Đoạn kế tiếp bắt đầu từ 66,830 giây nguồn. Cùng một điểm nối 3,600 giây có hai mép nguồn cách nhau 11,52 giây.
- **Phụ đề.** Trung vị 1,033 giây, ngắn nhất 0,4 giây, dài nhất 2,467 giây. Có bốn khoảng trống một hoặc hai khung hình. Hai điểm nối nằm bên trong một cụm chữ, ở 28,400 và 61,500 giây. Không ép mỗi lần cắt hình thành một lần đổi chữ.
- **Lớp phủ.** Hai ảnh và một video không có tiếng ở 6,800–10,300, 27,433–33,000 và 34,567–41,333 giây. Ảnh thứ hai bắc qua ba điểm nối. Tại 28,400 giây cả ảnh và phụ đề đều đang tiếp diễn. Đây là ca kiểm thử tốt nhất cho thao tác nới mép.
- **Hình và tiếng.** Tiêu đề 3,6 giây, Phudu Bold 12 chữ đen. 147 cụm Phudu Bold 8 màu `#FFD900`. Cả 63 clip tham chiếu fade đầu/cuối 100 ms, khử ồn bật, gain 1. Có ba Mix và hai Blur dài 200 ms. Cờ chồng lấn của hai loại khác nhau dù track chính lưu liền mạch. Không trừ thẳng tổng thời lượng hiệu ứng khỏi video.
- **Màu.** Dữ liệu đang lưu có `brightness = −0.1`, `contrast = +0.1`, `saturation = −0.1`, `Smooth = 0.4`. Hướng dẫn dựng hiện hành dùng Exposure −5, Contrast +5, Saturation −5. Giữ thông số của dự án đang mở. Không quy đổi trực tiếp brightness sang exposure hoặc coi cỡ chữ CapCut là pixel.

### Điều học được từ MCP cục bộ

`server.py` phân trang transcript theo phiên bản, hỗ trợ `compare_takes` và xem trước thay đổi. `inspection.py` quy ước track video đầu tiên là track chính. `offline_preview.py` dựng tiếng và hình track chính, còn `watch_player` kiểm tra bản phối của CapCut. Trong `revisions.py`, sửa mép video đòi đúng một track video, từ chối một số chuyển cảnh liền kề và trường hợp cắt ngang chữ. Vì vậy bản hiện tại có lớp phủ nằm ngoài phạm vi sửa mép của công cụ này. RushDino cần vai trò track rõ ràng, liên kết lớp và cùng một mô hình dựng cho người lẫn bot.

## Thử nghiệm thời gian độc lập

Dùng FFmpeg 8.0.1 trên máy, chỉ lấy độ dài và vị trí các đoạn. Tạo nguồn màu xen kẽ và âm đơn tần ở 48 kHz, mô phỏng thời điểm hiện chữ và ảnh bằng các vạch màu. Mã hóa H.264/AAC ở 90 × 160, giải mã lại và lấy mẫu ba vùng trên từng frame. Các bộ lọc có trong [tài liệu FFmpeg](https://ffmpeg.org/ffmpeg-filters.html).

| Cách làm | Kết quả |
| --- | --- |
| Ghép tiếng 63 đoạn sau `atempo=1.3` | 7.590.088 mẫu thay vì 7.584.000, dư 6.088 mẫu, khoảng 126,8 ms |
| Tính số mẫu mỗi đoạn từ hai biên frame tuyệt đối, bù hoặc cắt đuôi tiếng thử rồi fade 100 ms, ghép chung hình và tiếng | `ffprobe` báo cả hai luồng 158,000 giây. Giải mã được 4.740 frame. Ba vùng kiểm tra đều khớp lịch dự kiến ở mọi frame. |
| Đo tần số ở hai phía mỗi điểm nối trên AAC đã giải mã | Cả 62 điểm đều có đúng âm thử tại hai cửa sổ 20 ms đặt ở −40 và +40 ms. Dữ liệu PCM giải mã thô có thêm 768 mẫu ở cuối so với lịch phát. Khi so phải phân biệt số mẫu giải mã và thời lượng luồng. |

Kết quả chỉ xác nhận cách lập lịch trên tín hiệu thử. Không dùng cắt đuôi mù với giọng thật. Cần lấy dư tiếng ở hai mép, bù độ trễ xử lý và nghe âm tiết đầu/cuối. Chưa đo độ trễ tua trên MOV 4K, chất lượng ASR tiếng Việt, độ chính xác chữ, màu, retouch, hiệu ứng hay đồng bộ khi phát trên thiết bị thật. Những tiêu chí này nằm trong [kế hoạch triển khai](video-editor-implementation-plan.md).
