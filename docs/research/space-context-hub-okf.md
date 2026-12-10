# Space gồm Knowledge và Library

| Khu vực | Người dùng vào đây khi muốn | Ví dụ |
| --- | --- | --- |
| **Knowledge · Tri thức** | Tra cứu điều đã được biên soạn để dùng lâu dài, cùng phạm vi áp dụng và căn cứ. Người và bot có thể đề xuất bổ sung, đính chính và đọc nguồn của từng trang. | Quy ước nhận diện, cách tính ngân sách, quyết định chọn bản phối, bài học sau một lần phát hành. |
| **Library · Thư viện tài nguyên** | Tìm thứ đã nhận, đang cùng làm hoặc đã bàn giao. Mỗi tài nguyên giữ định dạng gốc và có thể có nhiều phiên bản. | Brief, PDF, bảng tính, file thiết kế, bản thu, project nhạc, timeline dựng video, phụ đề và bản xuất cuối. |

Trong điều hướng, dùng hai nhãn ngắn **Knowledge** và **Library**. Dùng **Nguồn** khi một trang hoặc một kết luận trích dẫn một tài nguyên. Một bản nhạc có thể là sản phẩm bàn giao hôm nay và là nguồn cho quyết định phối khí sau này.

Đề xuất vận hành phân biệt trí nhớ làm việc, thói quen trung hạn, tri thức dài hạn, quy tắc hành vi và kỹ năng. Dreaming xét bằng chứng và phạm vi trước khi đưa nội dung ra khỏi Memory đang dùng. [Nghiên cứu vai trò và luồng đọc context](context-hub-memory-va-truy-xuat.md).

## Từ một lần làm việc đến tri thức của đội

1. Người dùng đưa file vào Library của Space, hoặc bot lưu sản phẩm vào đó. Với tài liệu còn ở bản nháp chat, người dùng quyết định khi nào gửi hoặc đưa vào Space. Việc thêm file vào Library giữ nguyên nội dung và định dạng.
2. Khi có điều đáng dùng lại, người dùng có thể chọn **Tạo trang tri thức từ tài nguyên**, hoặc bot đề xuất một trang. Trang mới diễn đạt kết luận, ghi phạm vi áp dụng và trỏ đến đúng phiên bản tài nguyên làm bằng chứng. Những ghi chú do người dùng trực tiếp viết cũng có thể bắt đầu trong Knowledge.
3. Ví dụ, [kịch bản dựng bằng Markdown](examples/space-library/ra-mat/kich-ban.md) và [file phụ đề](examples/space-library/ra-mat/gioi-thieu.vi.vtt) cùng nằm trong Library. Một trang “Quy ước viết phụ đề tiếng Việt” mới thuộc Knowledge khi đội muốn áp dụng quy ước đó cho các video sau. Định dạng `.md` dùng được ở cả hai nơi.
4. Bắt đầu với tri thức theo Space. Về sau, **Kho tri thức của đội** có thể cho phép tìm và chia sẻ các trang đã chọn từ nhiều Space. Giữ một trang gốc, ghi Space xuất xứ và người phụ trách. Khi chia sẻ, kiểm tra riêng nội dung trang và quyền với các nguồn. Một kết luận có thể áp dụng chung trong khi giá, hợp đồng hoặc file nguồn vẫn có phạm vi riêng.

Hai khu vực là hai cách làm việc trong giao diện. Có thể thêm chúng cho một Space liên kết với thư mục sẵn có mà vẫn giữ đường dẫn và cấu trúc project của người dùng. Library có thể lọc theo loại, phiên bản và các lần bàn giao; mục Results hiện có trở thành một cách xem các sản phẩm đã giao. Knowledge là nơi biên soạn trang để người đọc và trao đổi theo OKF. Các ghi nhớ mà bot tự rút ra chỉ trở thành trang khi được chọn đưa vào kho. [Hành vi Space hiện tại](../features/spaces.md) · [Phạm vi Memory của bot](../features/memory.md).

## OKF trong Knowledge

Google Cloud giới thiệu OKF để trao đổi tri thức bằng Markdown và YAML. Trong v0.3, mỗi trang tri thức có trường `type`; các trường như `title`, `tags` và `sources` là tùy chọn. Tên loại do bên viết chọn. Một bộ có thể chứa tài sản nguyên bản như CSV hoặc PDF. Hai tên `index.md` và `log.md` dành riêng cho mục lục và lịch sử. [Đặc tả OKF v0.3, mục 3–5 và 8–9](https://github.com/open-knowledge-format/open-knowledge-format/blob/dfef2d1572aba0f9a1b7d305f6cf02836b62cce1/SPEC.md) · [Thông báo của Google Cloud](https://cloud.google.com/blog/products/data-analytics/introducing-okf-v0-3).

### Bố cục một bộ tri thức

| Thành phần đề xuất | Ai dùng và để làm gì |
| --- | --- |
| `knowledge/index.md` | Điểm bắt đầu của cả người dùng lẫn bot. Mô tả phạm vi của Space, chỉ đến các trang đang áp dụng và những bản lịch sử đáng giữ. |
| Trang có `type: Decision` | Ghi điều đã quyết định, phạm vi áp dụng và nguồn dẫn đến quyết định. Một ghi chú họp có thể là nguồn cho nhiều quyết định. |
| Trang có `type: Report` | Lưu bản tổng hợp được chọn để dùng lại. Báo cáo bot bàn giao đi vào Library trước. Trong bộ mẫu, hai trang dự toán được chọn để giải thích cả con số hiện tại lẫn con số đã báo trước đó. |
| `references/` trong bản xuất OKF | Chỉ chứa các phiên bản nguồn được đóng gói cùng các trang. Library có thể chứa cả project và sản phẩm chưa từng được trích dẫn. Trong mẫu, hai bảng cùng tên nằm ở `lan-01/` và `lan-02/`; các file dựng video nằm ngoài bộ OKF. |

Các thư mục `quyet-dinh/` và `bao-cao/` trong mẫu là cách sắp xếp của Space này. Kiểu tài liệu nằm ở `type`, nên một Space khác có thể sắp xếp thư mục theo dự án hoặc khách hàng.

## Lần theo một câu trả lời

1. Hỏi “Ngân sách hiện tại là bao nhiêu?”. Mục lục dẫn đến **Dự toán lần 2**, có tổng 15 triệu đồng. Trang ghi bảng lần 2 trong `sources` và gắn chú thích nguồn ngay sau con số.
2. Hỏi “Vì sao tăng 3 triệu?”. Cùng trang dẫn về cả hai CSV. Đối chiếu dòng hạ tầng cho thấy số tiền tăng từ 4 lên 7 triệu.
3. Mở **Dự toán lần 1** từ lịch sử. Trang giữ số 12 triệu và nguồn của lần 1. `status: deprecated` cùng `superseded_by` giúp tìm bản hiện hành khi cần. Khi người dùng chủ động mở trích dẫn lịch sử, giao diện phải hiển thị đúng bản được trích.

## Giữ đúng nguồn khi đưa vào RushDino

- **Bên trong ứng dụng.** Với file đính kèm đã được Context Hub lưu, lấy URI `rushdino://source/<revision-id>` thực từ lượt đọc được phép để điền `sources[].resource`. Mã phiên bản và SHA-256 của nội dung là hai giá trị khác nhau. Kiểm tra quyền đọc khi mở nguồn và quyền chia sẻ khi xuất bản từ chat sang một Space. [Công cụ đọc nguồn](../../crates/server/src/agent_tools/context_source.rs) · [Kho phiên bản](../../crates/server/src/context_hub.rs).
- **Trong bản xuất.** Chép đúng các phiên bản người xuất được phép chia sẻ, dùng đường dẫn tương đối cho `sources[].resource` và ghi SHA-256 vào trường mở rộng `x-rushdino-sha256`. Trường này là quy ước đề xuất của RushDino. Bộ mẫu dùng các file thật đi kèm để mở ngoại tuyến. Với nguồn thiếu quyền, phải để người dùng biết nguồn nào bị bỏ ra trước khi chia sẻ.
- **Khi sửa như Notion.** Trình soạn thảo cần tách phần YAML khỏi phần nội dung đang sửa. Lưu một thay đổi trong đoạn văn phải giữ các trường lạ, nguồn và chú thích. Trình mở link cần biết file hiện tại và gốc của bộ để xử lý cả đường dẫn tương đối và đường dẫn bắt đầu bằng `/`. Desktop hiện có cơ chế quay về sửa mã nguồn khi định dạng trực quan có thể làm mất cú pháp. [Trình soạn thảo](../../crates/desktop/src/views/file_window/text.rs) · [Luồng mở liên kết](../../crates/desktop/src/views/links.rs).
- **Khi bot giao kết quả.** Đề xuất chụp cả phiên bản báo cáo và các phiên bản nguồn đã đọc tại thời điểm giao. Link trong tin nhắn cũ mở bản đã giao. File đang biên soạn và mục lục hiện hành có thể tiếp tục thay đổi. Kết quả Space hiện lưu cả thông tin đường dẫn nên còn cần tích hợp phần phiên bản đầu ra. [Luồng Context Hub và phần phiên bản đầu ra](context-hub-first-flow.md).
- **Khi xét độ tin cậy.** Dùng `status` cho vòng đời. Dùng `generated` và `verified` khi có bằng chứng ai viết hoặc đã kiểm tra. Bot không cấp nhãn “người dùng đã xác nhận” từ việc người dùng mở trang hay bấm Lưu. Sau khi nội dung thay đổi đáng kể, lần duyệt cũ chỉ còn giá trị lịch sử. [Đặc tả, mục 5](https://github.com/open-knowledge-format/open-knowledge-format/blob/dfef2d1572aba0f9a1b7d305f6cf02836b62cce1/SPEC.md#5-provenance-trust-and-lifecycle).

## Thứ tự tích hợp đề xuất

| Bước | Khi nào có thể coi là đạt |
| --- | --- |
| 1. Thêm Knowledge và Library cho một Space | Từ Knowledge mở được kết luận và đúng phiên bản CSV trong Library. Từ Library tìm thấy cả dự án video độc lập. Các file Markdown đang làm tiếp tục ở vị trí cũ. |
| 2. Tạo và sửa trang | Tạo được trang từ mẫu. Sửa một đoạn văn, lưu rồi mở lại. Các trường YAML chưa biết và liên kết nguồn còn nguyên. Chuyển qua lại các chế độ xem không ghi lại file. |
| 3. Xuất bản kết quả có nguồn | Chỉ dùng nguồn thuộc phạm vi cho phép. Giao hai báo cáo từ hai CSV cùng tên. Sau khi mất mạng và khởi động lại, mỗi lần giao xuất hiện một lần và từng link cũ mở đúng nội dung. |
| 4. Xuất bộ dùng ngoại tuyến | Chạy bộ kiểm tra tham chiếu với `--strict` trên thư mục xuất. Mở các link ở máy khác, đối chiếu checksum và xác nhận nguồn ngoài phạm vi chia sẻ không có trong gói. |
| 5. Chia sẻ tri thức giữa các Space | Một thành viên tìm được trang mà đội đã chia sẻ, thấy được Space gốc và phạm vi áp dụng. Người thiếu quyền với một nguồn riêng tư không thể đọc nội dung nguồn đó qua mục lục, kết quả tìm kiếm hoặc bản xuất. |
