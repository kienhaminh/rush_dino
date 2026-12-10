# Vai trò của Context Hub, Dreaming và luồng đọc của agent

Đề xuất cho RushDino, tháng 12/2026. Space có hai nơi làm việc là Knowledge và Library. Brain cung cấp Memory, Skills và nơi tra cứu tri thức đã chia sẻ từ các Space. Các hành vi bên dưới là thiết kế đề xuất, trừ phần mô tả hiện trạng.

[Kế hoạch triển khai, phụ thuộc và kiểm thử trên app](context-hub-implementation-plan.md)

## Vai trò trước, thời hạn sau

| Thành phần | Nó giữ gì? | Ai dùng, vào lúc nào? |
| --- | --- | --- |
| Context window | Phần thông tin model đang nhìn thấy ở lần suy luận này, gồm yêu cầu, hội thoại gần đây, kết quả công cụ, trang đã đọc và tiến độ. | Runtime lắp context cho lượt hiện tại. Lịch sử chat và trạng thái giúp tiếp tục công việc có thể tồn tại lâu hơn cửa sổ. |
| Memory | Sở thích, thói quen và kinh nghiệm còn hữu ích qua nhiều lần làm việc, kèm bằng chứng và phạm vi người dùng, bot hoặc Space. | Dreaming tổng hợp và xem xét lại. Agent nhớ lại phần liên quan. Một sở thích cá nhân vẫn có thể hữu ích nhiều tháng. |
| Knowledge | Kiến thức được duy trì lâu dài, gồm quyết định, định nghĩa, quy chuẩn, quy trình nghiệp vụ và ngoại lệ. Trang OKF có thể dẫn đến đúng phiên bản nguồn trong Library. | Người hoặc bot biên soạn. Agent đọc trang hiện hành khi cần và đọc bản cũ khi câu hỏi chỉ rõ thời điểm. |
| Library | Tệp đã nhận, project đang làm và sản phẩm đã giao. Cùng tên file có thể có nhiều phiên bản. | Người và bot đọc, sửa hoặc bàn giao tài nguyên. Một file vẫn có giá trị dù chưa có trang Knowledge nào trích dẫn. |
| Skills | Cách agent thực hiện một tác vụ cụ thể, gồm lúc dùng, đầu vào, thao tác, công cụ và cách kiểm đầu ra. Skill dẫn tới quy trình hoặc quy chuẩn theo dự án trong Knowledge. | Agent tìm skill bằng mô tả, nạp hướng dẫn thực thi khi nhận đúng việc, và mở thêm tài liệu hoặc mẫu khi cần. |

Một quy trình nghiệp vụ có thể tồn tại trước khi có Skill. Ví dụ trang Knowledge quy định ai duyệt phụ đề, xử lý ngoại lệ thế nào và bộ phận nào sở hữu quy chuẩn. Skill xuất phụ đề dùng quy trình đó, đọc transcript, căn thời gian và kiểm file WebVTT. Nếu thay công cụ dựng, chỉ Skill cần đổi. Nếu thay tiêu chuẩn trình bày, sửa trang Knowledge và các bài kiểm tra phụ thuộc tiêu chuẩn đó.

### Quy tắc nằm ở đâu và áp dụng ở đâu?

Đề xuất gộp việc quản lý quy tắc vào ba nơi đang có. Memory giữ chỉ dẫn trực tiếp đã ghim và phân biệt nó với thói quen suy ra. Knowledge giữ chính sách, quy ước của đội hay dự án ở một bản chính có phiên bản. Skill giữ điều kiện và bước kiểm tra riêng của thao tác. Nếu một bước kiểm tra dùng chính sách chung, Skill trỏ đến trang Knowledge tương ứng. Với chính sách cần áp dụng bắt buộc, người có thẩm quyền kích hoạt một tham chiếu đến phiên bản chính sách cho phạm vi được chọn. Sửa trang tạo bản mới để xem xét; quy định đang hiệu lực tiếp tục trỏ đến phiên bản đã kích hoạt.

Hai chiều độc lập xác định phạm vi: **bot nào** nhận chỉ dẫn (một bot, một nhóm bot, cả đội) và **trong hoàn cảnh nào** (mọi nơi được phép, một Space, một kênh, một cuộc trò chuyện, hoặc một chủ đề trong nhóm). Chẳng hạn, mặc định ngôn ngữ thuộc về nhóm khách hàng tại Seoul có thể áp dụng cho mọi bot tham gia nhóm đó; một chỉ dẫn riêng cho bot dựng phim trong nhóm chỉ áp dụng khi cả bot lẫn nhóm đều khớp. Gắn phạm vi với định danh cuộc trò chuyện và tài khoản kết nối. Hai nhóm cùng tên, hoặc hai nhóm cùng dùng tiếng Hàn, vẫn có thể có quy ước khác nhau.

Đầu mỗi lượt, runtime xác định phạm vi từ nơi nhận và bot đang chạy, rồi nạp những chỉ dẫn đang hiệu lực và phù hợp với đối tượng được phép nhận. Chỉ dẫn riêng có thể thay mặc định chung khi người đặt có quyền và mặc định cho phép ngoại lệ. Ví dụ, một nhóm có thể chọn trả lời bằng tiếng Hàn thay cho mặc định tiếng Anh. Giới hạn chia sẻ file nội bộ vẫn có hiệu lực trong cả hai nhóm. Khi hai chỉ dẫn ngang quyền mâu thuẫn mà chưa có bản nào thay thế bản kia, làm rõ với người phụ trách trong đúng phạm vi. Agent có thể tra Knowledge để đọc ví dụ và lý do; việc áp dụng giới hạn bắt buộc do runtime đảm trách.

Dreaming có thể gộp ghi nhận trong đúng phạm vi, hoặc đề xuất nâng một quy ước địa phương thành chính sách đội. Việc lặp lại trong một phòng chat không tự mở rộng đối tượng áp dụng. Khi điều tra một câu trả lời, cần xem được nguồn, phạm vi và phiên bản quy tắc đã dùng cho lượt đó.

**Hiện trạng.** Pin hiện có hai đích là bot riêng và cả đội. Tin nhắn và cuộc trò chuyện được lưu làm bằng chứng cho pin. Thiết kế bật chính sách theo từng phòng hoặc từng chủ đề ở trên là phần cần bổ sung. Kênh bên ngoài hiện có ranh giới riêng đối với việc thay đổi chỉ dẫn của bot. [Pin và phạm vi](../../crates/agent/src/pinned_instructions.rs) · [Công cụ Memory](../../crates/agent/src/tools/memory.rs).

## Ba cơ chế có thể học từ dự án khác

| Nguồn | Cách họ xây | Quyết định đề xuất cho RushDino |
| --- | --- | --- |
| Andrew Ng, Context Hub | Bước build quét `DOC.md` và `SKILL.md`, đọc frontmatter, gộp các biến thể và lập chỉ mục BM25. CLI tìm mục rồi lấy đúng tài liệu. Phiên bản chọn trong CLI có thể là phiên bản SDK mà tài liệu mô tả. Ghi chú cục bộ gắn riêng với mục, được mở theo yêu cầu. [Mã build](https://github.com/andrewyng/context-hub/blob/main/cli/src/commands/build.js) · [Content guide](https://github.com/andrewyng/context-hub/blob/main/docs/content-guide.md) · [Annotations](https://github.com/andrewyng/context-hub/blob/main/docs/feedback-and-annotations.md) | Tách danh mục để khám phá, bản nội dung để đọc và ghi nhận kinh nghiệm. Trong RushDino cần phân biệt phiên bản của đối tượng được mô tả với revision của chính trang mà bot đã đọc. |
| LangSmith Context Hub | Nhóm file được phát hành bằng commit, có lịch sử, bình luận và tag. Ví dụ LLM Wiki có ba luồng: nhập nguồn để cập nhật trang, tra mục lục rồi hỏi, và rà mâu thuẫn hoặc liên kết hỏng. Đây là một ứng dụng mẫu xây trên Hub. [Giới thiệu sản phẩm](https://www.langchain.com/blog/introducing-context-hub) · [Mã ví dụ LLM Wiki](https://github.com/langchain-ai/deepagents/tree/main/examples/llm-wiki) | Tách việc bot đọc khi làm nhiệm vụ khỏi việc xuất bản phiên bản tri thức mới. Một lượt có thể ghi nhận đề xuất chỉnh trang trong khi vẫn trích đúng bản nó đã dùng. |
| Agent Skills và cách nạp context theo nhu cầu | Agent Skills tách mô tả ngắn, hướng dẫn lúc kích hoạt và tài nguyên đọc thêm. Anthropic mô tả cách kết hợp context ban đầu với truy xuất khi cần. [Đặc tả Agent Skills](https://agentskills.io/specification#progressive-disclosure) · [Context retrieval and agentic search](https://www.anthropic.com/engineering/effective-context-engineering-for-ai-agents) | Giữ phần thao tác đủ dùng trong Skill. Tài liệu dùng chung, hay đổi theo Space, có thể được tham chiếu một lần từ Knowledge. |

## Dreaming quyết định điều gì?

Tuổi của một ghi nhớ là tín hiệu đến kỳ xem xét. Để chọn đích, Dreaming cần quay lại bằng chứng gốc, xét các lần quan sát độc lập, các lần người dùng sửa hoặc bác bỏ, phạm vi ban đầu và liệu kết luận có còn đúng.

| Trường hợp | Xử lý đề xuất |
| --- | --- |
| Một sở thích vẫn đúng với riêng người dùng | Gộp các ghi nhận trùng, giữ trong Memory của đúng phạm vi. Sở thích được dùng lâu có thể tiếp tục ở đây. |
| Nhiều lần phải giải thích cùng một sự kiện, quyết định hoặc quy trình ổn định | Tìm trang hiện có rồi đề xuất sửa hoặc tạo trang OKF có dẫn nguồn. Đề xuất có thể ở trạng thái nháp. Xuất bản sang phạm vi đội cần đúng quyền và bằng chứng phù hợp để chia sẻ. |
| Người dùng trực tiếp nói một chỉ dẫn lâu dài | Có thể tạo pin đúng phạm vi ngay. Với hành vi được suy ra từ phản hồi, dùng đường Guidance cùng các kiểm tra đang có. Một câu chép trong PDF hay một đoạn do bot tự viết chỉ đóng vai trò tư liệu. |
| Ghi nhớ hết tác dụng, bị sửa, trùng hoặc đã có trang thay thế | Gỡ khỏi tập Memory được gọi lại mặc định. Giữ nguồn, lịch sử và liên kết tới nội dung thay thế nếu có. Nếu bản thân bằng chứng còn mâu thuẫn, ghi rõ ngoại lệ hoặc giữ đề xuất chờ làm rõ. |

Khi chuyển đổi, chỉ ngừng gọi lại bản Memory cũ sau khi trang hoặc quy tắc đích đã được ghi thành công và có hiệu lực ở đúng phạm vi. Lưu quan hệ giữa ghi nhớ, bằng chứng và revision đích để chạy lại sau gián đoạn mà không sinh bản thứ hai. Từ chối một bản nháp vẫn giữ ghi nhớ gốc nếu nó còn hữu ích. Đây là điểm khác với việc đặt lịch tự động chuyển mọi mục sau một số ngày.

Thiết kế hiện tại của RushDino lưu Memory trong SQLite, dùng ngắn hạn/dài hạn để phân loại **mức truy cập**, và dành việc chỉnh bản ghi dẫn xuất cho Dreamer. Knowledge trong thiết kế Brain cũ vẫn ở giai đoạn kế hoạch và Dreamer chưa có đường xuất bản trang OKF. Có thể triển khai bước đề xuất trang mà vẫn dùng lại cơ chế bằng chứng, phạm vi và Undo hiện có. [Quy tắc Memory và Knowledge hiện tại](../features/memory.md) · [Kiểm tra bằng chứng của Dreaming](../../crates/agent/src/dreaming/consolidate/guards.rs).

## Chuẩn bị context cho mỗi lần bot thức dậy

**Trong lúc bot ngủ**, lưu bền sự kiện đến, việc đang chờ, kết quả đã giao và tham chiếu đến các phiên bản liên quan. Chỉ mục tài liệu có thể cập nhật khi file đổi; Dreaming định kỳ gộp kinh nghiệm hoặc đề xuất tri thức mới. Bot phải tiếp nhận được yêu cầu đến ngay cả khi Dreaming chưa chạy.

**Bot đang thức cũng có thể chuẩn bị context cho bot đang ngủ.** Ví dụ, bot Âm thanh lưu bản phối v3 vào Library và cập nhật ghi chú của dự án cho bot Dựng phim: “v3 đã cân lại tiếng thoại ở giây 12”, kèm liên kết đến đúng bản phối. Ghi chú có thể dành cho một bot trong một nhiệm vụ, hoặc dùng chung cho Space. Bot có quyền có thể thêm ghi chú, đính chính nội dung cũ hay cập nhật tài liệu chung. Ghi tác giả, phạm vi và phiên bản gốc của lần sửa. Nếu hai bot sửa cùng bản, phát hiện xung đột để giữ được cả hai đóng góp. Bản ghi này là thông tin do bot đồng nghiệp cung cấp; Memory riêng và chỉ dẫn của người dùng tiếp tục theo cơ chế quản lý tương ứng.

Việc lưu thay đổi chỉ cập nhật dữ liệu bền. Nó không tạo tin inbox chờ xử lý, task hay sự kiện đánh thức bot nhận, kể cả gián tiếp qua việc lập chỉ mục. Dispatcher hiện rà lại các hàng đợi có tin chờ nên chỉ tắt thông báo tức thời vẫn có thể khiến bot thức ở nhịp kế tiếp. Khi cần bot hành động ngay, bot gửi mới dùng đường giao việc hiện có. [Vòng lặp dispatcher](../../crates/agent/src/inbox_dispatcher/mod.rs)

**Lúc đánh thức**, runtime lấy sự kiện kích hoạt làm điểm bắt đầu: bot nào, ai yêu cầu, trả lời ở cuộc trò chuyện nào, thuộc Space nào nếu có, và đang bắt đầu việc mới hay tiếp tục việc dở. Với việc dở, kèm bước cuối đã hoàn tất và những gì còn chờ. Xác định quyền và chỉ dẫn hiện hành ở đích trả lời. Một tin nhắn trỏ đến file đã gửi tiếp tục trỏ đến đúng phiên bản đó sau khi bot ngủ hoặc server khởi động lại.

Chốt một mốc phiên bản lúc dựng context cho lượt. Các cập nhật liên quan đã ghi bền trước mốc và còn quyền đọc xuất hiện dưới dạng tóm tắt cùng liên kết. Nếu người dùng chỉ định một bản cũ, giữ bản được yêu cầu. Cập nhật đến sau mốc dành cho lượt kế tiếp. Khởi động lại vẫn lấy được ghi chú từ kho bền.

**Ví dụ nghiệm thu.** Cùng một bot nhận hai tin ở hai nhóm dùng ngôn ngữ khác nhau. Mỗi nhóm có một file cùng tên và một phiên bản đã gửi. Cho bot ngủ giữa hai lần nhận. Khi thức, bot phải trả lời vào đúng nhóm, theo ngôn ngữ của nhóm và trích đúng phiên bản. Phát lại sự kiện đã giao để kiểm tra bot không gửi thêm câu trả lời. Đây là bài thử đề xuất. [Luồng inbox và đánh thức bot trong RushDino](../features/team.md)

Một ca riêng cho cập nhật im lặng: để bot Âm thanh ghi rồi sửa ghi chú trong lúc bot Dựng phim ngủ. Chờ qua nhịp dispatcher và khởi động lại server. Trước yêu cầu thật, bot Dựng phim có 0 lượt chạy và 0 lần gọi model. Khi người dùng yêu cầu tiếp tục dựng phim, bot thấy bản ghi chú đã sửa đúng một lần trong context, mở được bản phối v3 và trả lời trong đúng cuộc trò chuyện. Một lượt ở Space khác không thấy ghi chú của dự án này.

1. **Runtime cấp phần tối thiểu.** Yêu cầu hiện tại, Space, quy tắc đang có hiệu lực, công cụ được phép và tham chiếu file mà người dùng đã chỉ định. Với yêu cầu rõ như “mở đúng file tôi vừa gửi”, đi thẳng tới revision đó.
2. **Agent xác định điều còn thiếu.** Với việc quen thuộc, tìm rồi nạp Skill. Nếu Skill khai báo cần quy chuẩn phụ đề của Space, mở đúng trang hiện hành trước khi chạy bước liên quan. Với câu hỏi mở, cho agent tìm trong Knowledge và lặp lại việc tìm khi bằng chứng ban đầu chưa đủ. Đây là chỗ dùng Agentic RAG. [Các kiến trúc truy xuất của LangChain](https://docs.langchain.com/oss/python/deepagents/retrieval#rag-architectures).
3. **Đọc sâu có giới hạn.** Kết quả tìm chỉ cần tiêu đề, phạm vi, trạng thái, đoạn liên quan và revision. Mở chi tiết hoặc nguồn Library khi cần kiểm chứng. Lọc theo quyền ngay ở tìm kiếm và kiểm lại lúc mở. Đặt ngân sách lượt tra và token. Nếu thiếu bản quy chuẩn bắt buộc, nêu chỗ thiếu trước khi bàn giao kết quả phụ thuộc vào nó.
4. **Giao kết quả có thể kiểm lại.** Lưu revision của Skill, trang Knowledge và file nguồn thực sự dùng. Trong cùng lượt, tiếp tục đọc các revision đã chọn. Khi người dùng hỏi bản mới nhất sau đó, phân giải lại bản hiện hành; khi mở câu trả lời cũ, mở đúng bằng chứng của lượt cũ.

RushDino đã có `skill_search` → `skill_load`, công cụ `context_source` đọc revision và đường nạp pin/Guidance vào prompt. Phần cần bổ sung trước là danh mục Knowledge theo phạm vi, tìm và mở đúng revision, cùng nhật ký lượt đọc. Có thể thử tìm từ khóa trước bằng kinh nghiệm FTS5/BM25 đã có trong Memory. [Nạp Skill](../../crates/agent/src/tools/skill_load.rs) · [Đọc nguồn](../../crates/server/src/agent_tools/context_source.rs) · [Lắp prompt](../../crates/agent/src/system_prompt.rs) · [Truy vấn Memory](../../crates/agent/src/dreaming/records/queries.rs).

## Phép thử quyết định có nên mở rộng

So sánh tìm trước một lần và để agent tự tìm dưới cùng model, cùng tập tài liệu và ngân sách. Dùng ca trả lời có trích chính sách và ca quyết định mới thay thế quyết định cũ trong bộ eval của dự án. Thêm một yêu cầu chỉ định file trực tiếp, một quy chuẩn còn thiếu và một câu hỏi từ Space không có quyền đọc. Đo đúng câu trả lời **và** đúng revision, số lượt tra thừa, token và độ trễ. Đánh giá Dreaming riêng bằng ca sở thích cá nhân kéo dài, phản hồi bị bác bỏ và gián đoạn giữa xuất bản với dọn Memory. Các ca này là kế hoạch đánh giá, chưa phải kết quả thực nghiệm. [Các ca C2 và C11](../../crates/server/tests/eval/scenarios/docs_text.rs).
