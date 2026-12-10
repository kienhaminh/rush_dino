# Kế hoạch triển khai Context Hub cho RushDino

Ngày 10/12/2026. Kế hoạch dựa trên working tree của nhánh `dev` tại HEAD `bd530fdf7`, bao gồm các thay đổi đang có trên máy.

**Đích nghiệm thu.** Bot Âm thanh lưu bản phối v3 và sửa ghi chú cho bot Dựng phim. Bot Dựng phim tiếp tục ngủ, kể cả khi server khởi động lại. Khi người dùng yêu cầu dựng tiếp trong nhóm Seoul, bot nhận đúng nhiệm vụ, ngôn ngữ và chỉ dẫn của nhóm, mở đúng bản phối cùng ghi chú đã sửa, nạp Skill và tra quy chuẩn của Space. Bot giao một kết quả có thể mở lại với đúng phiên bản nguồn. Sau này đội có thể chọn một bài học từ công việc này để chia sẻ dưới dạng Knowledge.

## 1. Đường cơ sở trước khi triển khai

| Đã đối chiếu trong repo | Hệ quả cho kế hoạch |
| --- | --- |
| File đính kèm được upload theo phần, kiểm SHA-256, đọc theo revision qua `context_source`. Desktop đã có đường khôi phục bản nháp trước Gửi và tiếp tục các tin đã bấm Gửi. | Giữ ID và đường link cũ. Dùng các ca mất mạng, tắt hẳn app, gửi một lần và mở đúng byte làm hồi quy từ mốc đầu. [Kho nguồn](../../crates/server/src/context_hub.rs) · [Luồng và biên bản QA desktop](context-hub-first-flow.md) |
| Space có thư mục managed/linked, file chat, file Markdown sửa trực quan, chế độ source/preview và tạo bản `.md` riêng từ `.txt`. Result hiện ghi bot, chat, đường dẫn/URL mà chưa chốt byte của file đầu ra. | Bản bàn giao bất biến là lát cắt đầu tiên. Tái sử dụng cửa sổ soạn thảo và bổ sung bảo toàn metadata OKF. [Ghi Result](../../crates/server/src/spaces/store.rs) · [Editor](../../crates/desktop/src/views/file_window/text.rs) |
| Có Memory và Guidance theo phạm vi, pin cho riêng bot hoặc cả đội, dispatcher quét inbox, và đường tìm/nạp Skill. Brain → Knowledge hiện là màn hình chờ. | Phần mới gồm danh mục tri thức, ràng buộc theo môi trường, ghi context im lặng và lắp context khi thức. Giữ một Brain và một bộ máy Dreaming cho mỗi bản cài. [Pin](../../crates/agent/src/pinned_instructions.rs) · [Dispatcher](../../crates/agent/src/inbox_dispatcher/mod.rs) · [Brain](../../crates/desktop/src/views/brain/parts.rs) · [Kiến trúc](../architecture.md#the-core) |

## 2. Hợp đồng sản phẩm

- **Library** giữ file gốc, project, file đang làm và artifact đã giao. Markdown, thiết kế, nhạc, video và project nhiều file giữ định dạng của chúng. Hai khu vực của Space là **Library** và **Knowledge**; Results trở thành một cách xem các lần bàn giao trong Library.
- **Knowledge** là tri thức dài hạn được người hoặc bot biên soạn thành trang OKF v0.3. Trang có thể tham chiếu đúng revision trong Library. Tri thức dùng chung của đội trỏ về trang gốc cùng phạm vi đã cấp. Bộ mẫu và bản xem trước là dữ liệu thiết kế. [Cấu trúc OKF và cách chia Space](space-context-hub-okf.md) · [Bộ mẫu](examples/okf-context-hub/index.md)
- **Context window** giữ dữ liệu cần cho lượt hiện tại. **Memory** giữ thói quen và kinh nghiệm trung hạn có phạm vi. **Skill** cho biết cách thực hiện và kiểm đầu ra; quy chuẩn thay đổi theo dự án được đọc từ Knowledge.
- **Quy tắc nằm cùng nội dung mà chúng điều chỉnh.** Memory giữ lời dặn đã ghim, Knowledge giữ bản chính sách được kích hoạt, Skill giữ điều kiện và bước kiểm tra của thao tác. Phạm vi xét đồng thời bot nào và môi trường nào. Runtime thực thi quyền truy cập.
- **Để lại context** ghi dữ liệu bền; **Giao việc ngay** dùng đường đánh thức hiện có. Một bot có thể sửa ghi chú dùng chung khi có quyền. Thông tin do đồng nghiệp gửi giữ nguyên xuất xứ và không tự trở thành pin của người dùng. [Vai trò, Dreaming và sleep/wake](context-hub-memory-va-truy-xuat.md)

## 3. Thứ tự và phụ thuộc

| Mốc | Phụ thuộc | Kết quả có thể dùng hoặc kiểm thử độc lập |
| --- | --- | --- |
| M0. Khóa hành vi nền | Working tree hiện tại | Bộ dữ liệu QA và bằng chứng về hành vi cần giữ |
| M1. Phiên bản đầu ra và quyền | M0 | Từ chat hoặc Results mở đúng báo cáo và nguồn đã giao |
| M2. Library | M1 | Tìm file đang làm, bản đã giao, các phiên bản và quan hệ nguồn |
| M3. Context im lặng và thức dậy | M1 | Bot A cập nhật cho B; B chỉ đọc khi có yêu cầu thật |
| M4. Knowledge OKF | M1; cần M2 cho luồng điều hướng hoàn chỉnh | Tạo/sửa trang trực quan, mở nguồn và xuất bộ ngoại tuyến |
| M5. Chính sách theo bot và môi trường | M3; M4 cho chính sách từ trang | Cùng bot xử lý đúng hai nhóm với hai quy ước khác nhau |
| M6. Skill và Agentic RAG | M2–M5 | Agent tự chọn tài liệu cần đọc và dẫn lại đúng revision |
| M7. Dreaming và tri thức của đội | M4–M6 | Dọn Memory có lịch sử, chia sẻ chọn lọc qua các Space |
| M8. Chuyển đổi và phát hành | Sau khi các mốc tương ứng đạt | Dữ liệu cũ đọc được, restore được, có số liệu để mở rộng |

Sau M1 có thể triển khai song song Library, API Knowledge và bàn giao im lặng. **Bản dùng thử đầu tiên** ghép M1 + M3 trên chat và Results hiện có để chứng minh hành vi giữa hai bot, trước khi xây hết giao diện và tìm kiếm. Migration, kiểm quyền và backup bắt đầu từ M1 rồi được kiểm lại ở mỗi mốc.

### Các thao tác cần thống nhất giữa server, agent và desktop

| Thao tác | Đầu vào và kết quả quan sát được |
| --- | --- |
| Công bố Result | Nhận file hoặc manifest, đích giao và mã thao tác; lấy bot, run và nguồn đã đọc từ runtime. Trả biên nhận chứa revision đã giao. Retry cùng mã trả lại biên nhận cũ; dùng lại mã với nội dung khác phải báo xung đột. |
| Để lại hoặc sửa context | Nhận bot/phạm vi đích, văn bản, liên kết revision, mã thao tác và revision cha khi sửa. Trả revision của ghi chú đã lưu. Người ghi có thể biết việc lưu thành công; trạng thái bot nhận chỉ đổi khi có một trigger độc lập. |
| Mở lượt do sự kiện | Nhận mã sự kiện bền và định danh cuộc trò chuyện từ bộ điều phối; trả run cùng mốc context, những ghi chú được phép và tập chỉ dẫn có hiệu lực. Việc đọc lại một ghi chú không tự xác nhận rằng công việc đã hoàn thành. |
| Tìm và mở tri thức | Tìm trả danh sách ngắn theo phạm vi; mở theo ID và revision trả đoạn nội dung cùng nguồn. Lệnh mở “hiện hành” ghi lại revision cụ thể đã chọn. Link “bản đã trích” mở thẳng revision đó. |
| Đề xuất và áp dụng thay đổi từ Dreaming | Đề xuất mang bằng chứng, phạm vi và bản cha. Áp dụng trả một revision hoặc chỉ dẫn có hiệu lực và liên kết ngược đến Memory; từ chối, xung đột và Undo đều có trạng thái truy lại được. |

## 4. Gói công việc và tiêu chí hoàn thành

### M0 · Tạo bộ kiểm thử tái lập

- Dựng server thật, desktop macOS, hai bot, hai nhóm và hai Space trong `RUSHDINO_HOME` tạm. Tạo một Space managed và một Space liên kết. Dùng provider kiểm thử có đếm lượt gọi để phân biệt bot đang ngủ với bot đã chạy nhưng chưa trả lời.
- Fixture gồm hai CSV trùng tên khác byte, báo cáo Markdown, tài liệu OKF có trường YAML lạ, project dựng nhiều file và hai bản phối. Lưu digest dự kiến, đích chat, mã thao tác và số bản ghi. Kiểm trên kết nối local lẫn đường client/server từ xa.
- **Đạt khi** chạy lại luồng nháp và attachment hiện có, ghi nhận kết quả nền và tái hiện giới hạn Result cũ bằng cách sửa file sau bàn giao. [Bài integration](../../crates/server/tests/it/context_hub.rs) · [Editor native](../../crates/desktop/tests/space_rich_editor.rs)

### M1 · Lưu bản đã giao và nguồn gốc

1. **Schema và quyền.** Phân biệt ID tài nguyên, revision bất biến, SHA-256 của byte và lần giao. Mỗi lần giao ghi người/bot, lượt, đích, bản đầu ra và các revision nguồn thực sự được đọc. Mở rộng schema bằng migration bổ sung; cho link nguồn lịch sử tiếp tục phân giải. Hai chat có thể có byte giống nhau và quyền khác nhau.
2. **Ghi Result.** Chụp file ổn định bằng bộ đọc Space hiện có, kiểm tra bản cha khi có sửa đồng thời, rồi công bố revision, Result, nguồn gốc và bản ghi chờ giao trong một giao dịch. Dùng mã thao tác ổn định cho retry. Hai lần giao có chủ đích vẫn là hai lần giao riêng. Chỉ đưa dữ liệu đã hoàn tất vào danh mục.
3. **Mở lại.** Chat và Library/Results dùng chung đường mở bản đã giao. Có thao tác riêng để mở file đang làm. Result cũ chỉ biết path/URL giữ rõ trạng thái đó. Ghi nguồn theo lượt thực tế, không tin danh sách nguồn tự khai từ nội dung model.
4. **Đạt khi** giao A, sửa cả báo cáo và CSV thành B, giao B rồi mở lại được bốn digest đúng. Cắt kết nối ngay sau commit, dừng server hoặc desktop rồi retry: một lần công bố có một Result, một tin giao hiển thị. Từ chat ngoài phạm vi không thấy cả tên, snippet, nội dung và danh sách nguồn.

**Nơi thay đổi:** [migration và kho phiên bản hiện tại](../../crates/common/migrations/20261210190000_context_hub.sql), [Space tool](../../crates/server/src/agent_tools/spaces.rs), [store](../../crates/server/src/spaces/store.rs), [nguồn đã đọc](../../crates/server/src/agent_tools/context_source.rs), [desktop links](../../crates/desktop/src/views/links.rs).

### M2 · Library cho file và sản phẩm sáng tạo

- Thêm danh mục theo Space với tìm/lọc theo loại, tên, bot, chat, lần giao và lịch sử phiên bản. Kết nối các đường tạo, import, đổi tên, ghi từ bot, file chưa từng mở, media sinh ra ngoài Space và chia sẻ từ chat theo quyền. Giữ ID chat, mission và bố cục thư mục liên kết.
- Phân biệt file đang làm, URL, snapshot đơn và project nhiều file. Với project, revision có manifest đường dẫn tương đối và revision từng thành phần. Công bố manifest sau khi đủ thành phần, phát hiện file đổi giữa chừng. Với URL chỉ ghi nhận URL; nếu cần lưu nội dung trang thì tạo snapshot có thời điểm lấy.
- Bắt đầu bằng kho SQLite chia phần đã có cho lát cắt file đơn. Đo upload, dung lượng, backup và phục hồi trên media đại diện trước khi nâng giới hạn hiện hành. Nếu dùng kho blob riêng cho file lớn, đưa blob, manifest và nhật ký xóa vào hợp đồng backup/restore trước khi bật cho người dùng.
- Desktop mở đúng editor/viewer theo loại. Giữ file gốc khi import, cho chuyển `.txt` thành **bản sao** `.md`. Giao diện phân biệt nguồn đã ngoại tuyến với revision đã lưu. **Đạt khi** đổi tên hoặc ngắt thư mục liên kết vẫn mở được bản đã giao; cập nhật một track không làm bản project cũ lấy nhầm track mới. [Bộ đọc file](../../crates/server/src/spaces/files.rs) · [Desktop Spaces](../../crates/desktop/src/views/spaces/mod.rs)

### M3 · Bot chuẩn bị context cho bot đang ngủ

- Thêm một thao tác ghi chú bàn giao dành cho người/bot có quyền. Lưu ID, phạm vi Space/mission/chat, đối tượng nhận, tác giả, revision cha, nội dung và các revision tài nguyên. Retry dùng cùng mã thao tác. Sửa bản cũ báo xung đột và cho đọc lại; nhật ký giữ được cả tác giả lẫn bản trước.
- Với bàn giao giữa hai cuộc trò chuyện, ghi rõ bên cho phép chia sẻ, bot nhận và revision được chia sẻ. Bot được đọc đúng bản đã cấp. Liên kết trong ghi chú không tự mở quyền với các file khác của hội thoại gốc.
- Đường ghi và cập nhật chỉ mục chỉ tác động đến dữ liệu bền. Không tạo pending inbox, task, routine hay sự kiện có thể đánh thức gián tiếp. “Giao việc ngay” tiếp tục dùng luồng inbox. API kiểm quyền ghi ghi chú độc lập với quyền sửa Memory riêng hoặc chính sách của người nhận.
- Khi có trigger thật, xác định bot, người yêu cầu, tài khoản kết nối, nhóm/thread, Space/mission, việc dở và lần giao gần nhất. Chốt mốc đọc ở đầu lượt. Nạp tóm tắt ghi chú phù hợp đã commit và còn quyền; giữ link để đọc kỹ. Cập nhật đến sau mốc xuất hiện ở lượt phù hợp kế tiếp. Gắn tập revision đã chọn với run để retry cùng lượt không đổi nội dung hoặc sinh câu trả lời thứ hai. Kiểm lại quyền khi mở nguồn.
- Tích hợp cùng hợp đồng dựng context vào chat trực tiếp, inbox giao việc giữa bot, lượt từ kênh ngoài và routine. Mỗi đường lấy bot/đích từ sự kiện của chính nó. Đánh dấu tiến độ nhận ghi chú theo bot và phạm vi; một bot đọc không làm mất ghi chú của bot khác. Nếu tiến trình dừng trước khi ghi bền trạng thái lượt, lần phục hồi vẫn tìm được ghi chú.
- **Đạt khi** A ghi rồi sửa ghi chú trong lúc B ngủ, chờ dispatcher quét và restart server: B có **0 lượt chạy, 0 lần gọi model** do ghi chú. Khi có yêu cầu thật, B nhận đúng bản đã sửa, mở đúng file và trả lời một lần. Hai bot ghi đồng thời, phát lại sự kiện và ghi đúng lúc B đang thức đều cho kết quả xác định. [Dispatcher](../../crates/agent/src/inbox_dispatcher/mod.rs) · [Chuẩn bị lượt](../../crates/agent/src/engine/assistant_runs/prepare.rs)

### M4 · Knowledge theo OKF v0.3 và editor Markdown

- Tạo/đọc danh mục và trang có `type`; hỗ trợ kiểu chưa biết, `index.md`, trạng thái, trang thay thế, `sources` và chú thích theo kết luận. Cho tạo trực tiếp hoặc chọn tài nguyên Library để viết trang có nguồn. Markdown thường và bản nháp tiếp tục dùng được ở Library.
- Ghi riêng tác giả/lần sửa nội dung (`generated`) và lần xác nhận có thật (`verified`). Hiển thị trạng thái hiện hành, quá hạn hoặc bị thay thế. Sau khi nội dung đổi đáng kể, lần duyệt cũ vẫn xem được trong lịch sử; mở trang hoặc bấm Lưu không cấp nhãn đã duyệt.
- Tách frontmatter khỏi thân bài khi sửa trực quan. Giữ trường lạ, link, chú thích, dấu xuống dòng; chuyển chế độ không làm đổi byte. Khi editor không biểu diễn an toàn một cấu trúc, mở sửa source. Kiểm bản cha lúc lưu. Giải link tương đối theo file và link từ gốc theo bundle, trong giới hạn quyền của Space.
- Khi xuất offline, chép đúng các phiên bản được phép vào `references/`; ghi hash, chuyển đường dẫn và nêu rõ nguồn không được đóng gói. Khi nhập, đọc bộ OKF như tài liệu, nhận biết bản nháp và lịch sử. Thêm navigation **Library / Knowledge** vào Space; các liên kết từ Knowledge có thể mở trực tiếp nguồn trong Library.
- **Đạt khi** trên desktop thật sửa phần thân một trang OKF có trường lạ, bôi đậm/gắn link, lưu rồi mở lại, metadata và nguồn còn nguyên. Hai lần gửi số liệu trong bộ mẫu vẫn mở đúng CSV. Bộ xuất đạt validator v0.3 `--strict` với mẫu kiểm soát và mở ngoại tuyến ở thư mục mới. [Editor](../../crates/desktop/src/views/file_window/text.rs) · [Bộ OKF mẫu](examples/okf-context-hub/index.md)

### M5 · Cùng bot, đúng quy ước ở từng nơi

- Mở rộng bộ phân giải chỉ dẫn theo **người/bot nhận × môi trường**: bot riêng/nhóm bot/cả đội và Space/tài khoản kết nối/kênh/nhóm/thread. Dùng ID đã xác thực. Không đoán phạm vi từ tên phòng, nội dung tin hay ngôn ngữ.
- Lời dặn trực tiếp có thể ghim trong Memory. Chính sách chung trong Knowledge chỉ bắt buộc sau khi người có thẩm quyền kích hoạt **một revision cụ thể** cho phạm vi. Skill tham chiếu chính sách và giữ các bước kiểm tra của tác vụ. Quy tắc địa phương có thể thay một mặc định cho phép ngoại lệ. Runtime tiếp tục sở hữu quyền đọc, công cụ và phạm vi chia sẻ. Giữ tương thích pin cá nhân và pin cả đội hiện tại.
- Nạp chỉ dẫn bắt buộc trước bước dùng model; ghi lại nguồn và phiên bản có hiệu lực. Chính sách mới không tự kích hoạt khi sửa file hoặc được một bot nhắc lại. Xung đột ngang thẩm quyền cần được đưa về người quản lý đúng phạm vi.
- **Đạt khi** cùng bot trả lời DM tiếng Việt và hai nhóm cùng tên dùng hai quy ước khác nhau. Một thành viên đăng lời dặn trong kênh ngoài không thay được luật cả đội. Đổi policy giữa lượt giữ được khả năng giải thích lượt cũ; thu hồi quyền đọc có hiệu lực ở lần truy cập tiếp theo. [Pin hiện tại](../../crates/agent/src/pinned_instructions.rs) · [Lắp prompt](../../crates/agent/src/engine/bootstrap.rs)

### M6 · Tra cứu theo nhu cầu và dùng Skill

- Cấp công cụ tìm và mở Knowledge theo quyền; trả kết quả ngắn có phạm vi, trạng thái và revision. Bắt đầu với tìm từ khóa/FTS. Agent có thể mở đoạn, đọc sâu hơn hoặc lần về bằng chứng. Ghi chính xác Skill, trang và nguồn đã dùng cho từng kết quả.
- File đã chỉ định đi thẳng tới revision. Với tác vụ có Skill, tái dùng `skill_search` và `skill_load`, sau đó đọc quy chuẩn mà Skill cần. Với câu hỏi mở, cho agent tự quyết định khi nào tìm thêm, với ngân sách công cụ và token. Khi không có tài liệu phù hợp, nói rõ phần chưa xác định.
- **Đạt khi** chạy so sánh truy xuất cố định với Agentic RAG trên cùng model, dữ liệu và ngân sách. Đo tỷ lệ trả lời đúng **kèm đúng phiên bản**, số lượt tra thừa, token và p95. Gồm câu hỏi tiếng Việt, chính sách thiếu, bản lịch sử, yêu cầu mở file trực tiếp và truy vấn ngoài phạm vi. Chọn chiến lược theo loại việc từ kết quả đo. [Skill discovery](../../crates/agent/src/tools/skill_search.rs) · [Eval C2 và C11](../../crates/server/tests/eval/scenarios/docs_text.rs)

### M7 · Dreaming, dọn Memory và Knowledge dùng chung

- Dùng tuổi để lên lịch xem lại, rồi xét bằng chứng gốc, độ lặp độc lập, phản chứng và phạm vi. Dreaming có thể giữ sở thích cá nhân, gộp bản trùng, cho ngừng gọi lại mục hết hiệu lực, hoặc đề xuất trang Knowledge/quy ước. Sở thích lặp nhiều trong một nhóm vẫn thuộc nhóm đó. Giữ đường pin trực tiếp và kiểm tra Guidance hiện có.
- Khi chuyển từ mô hình hiện tại, giữ “truy cập nhiều/ít” như tín hiệu tìm kiếm độc lập với vòng đời. Memory lâu chưa được gọi lại vẫn có thể là sở thích cá nhân còn đúng. Không suy ra nhãn tri thức đã duyệt hay phạm vi chia sẻ từ nhãn dài hạn cũ.
- Gắn đề xuất với bằng chứng, phiên bản Memory và trang đích. Chỉ dọn bản cũ khỏi tập được recall sau khi đích đã ghi bền và có hiệu lực trong phạm vi cần thiết. Lưu lịch sử và hỗ trợ Undo. Chạy lại job sau crash không thêm trang, sửa rule hay dọn cùng một mục hai lần. Khi bị từ chối hoặc bằng chứng chưa đủ, giữ lại phần Memory còn hữu ích.
- Cho người có quyền chia sẻ trang từ Space sang kho đội. Brain → Knowledge tìm trên cùng trang gốc, thể hiện xuất xứ và phạm vi. Kiểm quyền trang và quyền mở từng nguồn riêng, kể cả với tiêu đề, snippet, cache và bản xuất. Chia sẻ bài học không tự cấp quyền file gốc.
- Khi nhiều trang cần đi cùng nhau, phát hành một bộ có danh sách revision cố định. Cho xem thay đổi so với lần phát hành trước và chọn lại bản áp dụng. Lượt đã chạy tiếp tục dẫn về bộ đã dùng kể cả khi nhãn hiện hành đổi.
- **Đạt khi** phát lại các ca sở thích cá nhân tồn tại lâu, yêu cầu rõ của operator, phản hồi bị bác, đề xuất trùng và gián đoạn giữa xuất bản/dọn Memory. Một trang có thể thấy từ cả Brain và Space; sửa một bản, mở lại được bản đã trích trước đó. [Dreaming](../../crates/agent/src/dreaming/consolidate/mod.rs) · [Quy tắc hiện hành của Brain](../features/memory.md)

### M8 · Chuyển đổi, vận hành và phát hành

- Mở rộng schema trước, backfill theo lô có checkpoint, đối soát số lượng và digest từng loại; bắt các thay đổi mới trong lúc backfill. Chuyển đọc lần lượt: attachment → Result → file/bundle → Knowledge và bàn giao. Kiểm hai lần backfill cùng dữ liệu. Với lịch sử chỉ còn đường dẫn, hiển thị rõ mức bằng chứng có thật.
- Mỗi đợt có đường quay lại giao diện/đường đọc cũ trong khi vẫn giữ các revision đã xác nhận. Thử restore backup ở một home trống; đối chiếu byte, liên kết, quyền và các thu hồi sau mốc backup trước khi phục vụ. Dừng indexer vẫn mở được revision đã giao; khi chạy lại dựng được chỉ mục.
- Theo dõi dung lượng, upload dở, job tồn, xung đột ghi, lỗi toàn vẹn, số lần giao trùng, lượt bot thức ngoài dự kiến, tỷ lệ mở đúng nguồn và độ trễ lắp context. Đo trước khi chọn hạn mức lưu và ngân sách truy xuất mặc định. Ghi hành vi đã giao vào tài liệu tính năng và bảng thuật ngữ theo từng mốc. [State transfer và backup](../features/operations.md) · [Thiết kế lưu trữ](space-context-hub.md)

## 5. Kiểm tra phát hành

| Kiểm tra riêng | Bằng chứng cần bàn giao |
| --- | --- |
| Nháp trước Gửi | Khi offline, gõ tiếng Việt và chọn file ở chat A, tắt hẳn app, sửa file ngoài app, mở lại A rồi sang B. A còn đúng nháp và byte ban đầu, B độc lập; nối mạng vẫn có 0 tin gửi trước khi nhấn Gửi. |
| Đã nhấn Gửi, mất mạng hoặc restart | Ngắt mạng giữa chunk, sau khi server nhận và trước ACK; khởi động lại cả desktop lẫn server. Nhấn Gửi một lần, một tin người dùng và một câu trả lời nhìn thấy; link mở đúng digest. |
| Editor, Library và OKF | Tạo bản `.md` từ `.txt`, kiểm byte file gốc, sửa trực quan, source/preview, hai người cùng sửa và mở lại. Nhập tài liệu cũ và bundle có trường lạ. Đối chiếu nguồn từ chat, Results và trang Knowledge. |
| Cập nhật context trong lúc bot ngủ | Kiểm số run, model calls và pending inbox của bot nhận trước trigger, kể cả qua nhịp quét và restart. Sau trigger xác thực đích, mốc, quyền, bản ghi chú, số câu trả lời và nguồn. |
| Nhóm, quyền và Dreaming | Hai nhóm cùng tên, bot ở nhiều nơi, chỉnh rule giữa lượt, thu hồi nguồn và thử publish sai phạm vi. Đối chiếu cả kết quả tìm, link trực tiếp và bản xuất. |
| Di trú và phục hồi | Backfill hai lần xen ghi mới, rename/xóa đường dẫn cũ, thiếu blob, sửa project nhiều file khi chụp, cạn dung lượng, restore sang thư mục trống. So với danh sách revision đã xác nhận và các quyền còn hiệu lực. |

Ở mỗi mốc: test tập trung cho phần thay đổi rồi chạy `scripts/check.sh`. Các luồng desktop kiểm trên app macOS và dữ liệu dùng một lần; chạy Cargo desktop từ `crates/desktop/`. Chạy thêm test native có feature `visual-snapshot` cho editor. Lưu mã lượt/lần giao, digest, bộ đếm và ảnh giao diện cần thiết; ghi rõ phần nào dùng provider mô phỏng và phần nào đã đo bằng model thực. [Kiểm tra repo](../../scripts/check.sh) · [Quy ước repo](../../AGENTS.md)


## 6. Triển khai trong working tree

| Hành vi đã nối vào sản phẩm | Bằng chứng hồi quy |
| --- | --- |
| Library giữ file làm việc và biên nhận bàn giao. Một project chốt danh sách file, SHA-256 và đầu vào thực sự được đọc. Khi SQLite hết chỗ, việc công bố hoàn tác cả bản sao lẫn biên nhận. Sau khi có lại dung lượng, thử lại cùng mã giao sẽ trả về một Result. | [Result, project và lỗi hết dung lượng](../../crates/server/src/spaces/result_tests.rs) · [Nháp desktop qua nhiều tiến trình](../../crates/desktop/tests/composer_restart.rs) · [QA macOS với Finder và Quick Look](context-hub-first-flow.md) |
| Khi server bị tắt sau khi commit Result và trước khi trả lời, lần khởi động tiếp theo giao các link đã lưu vào đúng chat. Test tắt tiến trình hai lần, thay nội dung file đang làm rồi thử lại cùng yêu cầu. Lịch sử có một tin gửi, một tin giao, một Result; link trả đúng byte và phục hồi không gọi thêm model. | [Test server thật, provider mô phỏng](../../crates/server/tests/it/context_hub.rs) |
| Handoff cho bot đang ngủ có tác giả, người nhận, phạm vi, bản cha và số lần giao. Khi có trigger thật, bot nhận tóm tắt có giới hạn và mở được các ghi chú cũ thuộc lượt đó. | [Hai bot, restart và thu hồi quyền](../../crates/server/tests/it/context_handoffs.rs) · [Nhóm Telegram đã ghép](../../crates/server/tests/it/context_handoffs_channel.rs) |
| Space → Knowledge mở trang Markdown theo revision. Sửa trực quan giữ frontmatter nguyên byte. Duyệt, chia sẻ cho đội và xuất ZIP là ba thao tác riêng. Releases cho xem file thay đổi và chọn lại bộ dùng cho lượt kế tiếp. | [Editor native](../../crates/desktop/tests/space_rich_editor.rs) · [Phát hành, import, liên kết lịch sử, reindex và duyệt](../../crates/server/tests/it/knowledge_releases.rs) |
| Từ menu **Manage rule** của trang Policy, operator chọn đối tượng và môi trường, áp dụng một revision hoặc thu hồi. Thay revision kiểm tra binding cũ và cập nhật nguyên tử. Runtime nhận diện môi trường bằng ID, xử lý mức ưu tiên và đóng băng chỉ dẫn của lượt. | [Điều khiển trên desktop](../../crates/desktop/src/views/spaces/policies.rs) · [Hai nhóm trùng tên, thay rule và phát lại](../../crates/server/tests/it/context_policies.rs) |
| Bot tra Knowledge trong phạm vi được phép và ghi lại trang, nguồn, Skill đã đọc. Dreaming đề xuất; khi người dùng áp dụng, hệ thống ghi Knowledge, dọn bản Memory tương ứng và giữ đường Undo. | [Công cụ Knowledge](../../crates/server/src/agent_tools/knowledge.rs) · [Phục hồi đề xuất sau gián đoạn](../../crates/server/tests/it/knowledge_promotions.rs) |
| Di trú dùng lô 64 đường dẫn với checkpoint. Restore kiểm byte, manifest, archive và giữ quyết định thu hồi mới hơn trên cùng máy. | [State transfer](../../crates/server/src/state_transfer/transfer_tests.rs) · [Trạng thái vận hành](../../crates/server/src/context_admin/status.rs) |

Bộ so sánh retrieval cố định với Agentic RAG có sáu tình huống, cùng corpus, model và ngân sách yêu cầu. Bộ đo ghi độ đúng của câu trả lời kèm revision, số lần gọi công cụ, token và p95. Người dùng chọn chờ endpoint hoặc home thử nghiệm trước khi chạy model thật. Ca giới hạn số trang SQLite đã kiểm tra tính toàn vẹn khi hết dung lượng. Hiệu năng trên kho media sản xuất và khi hệ thống tệp thực sự đầy vẫn chưa được đo. [Bộ benchmark](../../crates/server/tests/eval/knowledge_retrieval.rs)

### Kiểm lại bản nháp và link trong câu trả lời

Trên macOS, mỗi lần mở lại trong bài test dùng một tiến trình GPUI mới. Bộ test dùng Composer, hàng đợi gửi và giao diện hiển thị câu trả lời của ứng dụng, kết nối với server dùng dữ liệu tạm và provider loopback mô phỏng. Nháp chưa gửi giữ nguyên văn bản, file và byte đã chọn khi người dùng sửa file ngoài app từ `ALPHA-731` thành `BETA-912`. Proxy bỏ phản hồi sau khi server đã nhận lệnh Gửi. Mở lại và kết nối lại cho đúng một tin người dùng và một câu trả lời hiển thị. Bấm link trong chính câu trả lời lấy từ API đã ký tải được bản `ALPHA-731`, với SHA-256 `1c08c3df9752f839515abb6b291a7ce4713d2e2318aac72212c86785f5ed9e40`. Phép thử này dùng cửa sổ GPUI offscreen. Lần quan sát Finder và Quick Look trực tiếp được ghi riêng trong biên bản ngày 10/12. [Test desktop](../../crates/desktop/tests/support/composer_e2e.rs) · [Biên bản trên app đầy đủ](context-hub-first-flow.md)

Để chạy lại từ thư mục gốc của repo trên macOS, dùng server test của cùng checkout. Hai bài desktop tự dùng dữ liệu thử nghiệm.

```sh
export RUSHDINO_HOME="$(mktemp -d)"
export RUSHDINO_DESKTOP_SERVERS_PATH="$RUSHDINO_HOME/servers.json"
cargo build --locked -p rushdino-server --features test-support --bin rushdino-server-it
cd crates/desktop
cargo test --locked --features visual-snapshot --test composer_restart --test space_rich_editor
```
