# Đề xuất áp dụng Backpass vào RushDino

Ngày nghiên cứu: 2026-09-29. Đây là bản nghiên cứu và lộ trình ban đầu.

Trạng thái triển khai hiện tại: worktree `feat/backpass-learning` có Learning cấp hệ thống cho Main + Project, bằng chứng tool và bài học dùng chung có duyệt/thu hồi, được chụp vào Epoch. Phần tự sửa skill/knowledge/code và tự chạy Experiment trong lộ trình dưới đây chưa được triển khai. Xem [kiểm chứng](backpass-learning/README.md). Learning review và bài học đã bị gỡ bỏ theo [ADR 0035](../adr/0035-dreaming-is-the-single-memory-writer.md); thiết kế hiện tại nằm ở [Memory](../design/memory.md).

Backpass được đọc tại commit `f13cc568657ab89c7afa52350f872a2a986d582e` (package 0.1.29). RushDino được đối chiếu tại HEAD `7131874a` cùng working tree hiện tại; có thay đổi đang làm dở từ trước, không bị sửa trong nghiên cứu này. Đây là phân tích mã nguồn, chưa phải kết quả benchmark hoặc chạy thử trên lịch sử thật của người dùng.

## Quyết định đề xuất

Xây vòng **Evidence → Issue → Improvement → Experiment → Promotion → Epoch** trong RushDino. Học thuật toán và các điều kiện kiểm soát của Backpass; ưu tiên triển khai native bằng Rust, dùng SQLite, providers và UI sẵn có. Không cần đóng gói CLI Backpass làm dependency sản phẩm ở bước đầu.

Giá trị chính: RushDino biết *quy trình nào cần sửa, vì sao, sửa ở đâu*, rồi kiểm chứng bản sửa trước khi dùng. Token tiết kiệm là một kết quả phụ; mục tiêu chính là giảm lỗi lặp lại và số lần người dùng phải sửa agent.

Phân biệt hai ứng dụng: chạy Backpass để cải thiện AGENTS.md của đội phát triển RushDino là một thử nghiệm công cụ riêng; tính năng được đề xuất ở đây cải thiện các agent đang chạy bên trong sản phẩm RushDino. Hai nơi có instruction, dữ liệu và quyền ghi khác nhau.

## Backpass thực sự làm gì

Tên “gradient descent” là ẩn dụ tối ưu văn bản; không cập nhật trọng số model. Backpass đọc transcript, rút gọn, dùng model đánh giá instruction, tổng hợp lỗi lặp lại, tạo patch trên bản staging rồi cho người dùng duyệt. Một bước analysis rẻ chạy cho từng transcript, synthesis chạy trên bằng chứng đã gom. Nguồn: [README tại commit nghiên cứu](https://github.com/kunchenguid/backpass/blob/f13cc568657ab89c7afa52350f872a2a986d582e/README.md).

Các phần đáng áp dụng:

- Phân biệt instruction hữu ích, instruction gây hại khi được làm theo, instruction bị bỏ qua, và thiếu instruction. Không lấy việc agent không tuân thủ làm lý do xóa một quy tắc đúng. [Analysis rubric](https://github.com/kunchenguid/backpass/blob/f13cc568657ab89c7afa52350f872a2a986d582e/src/prompts/analysis.md).
- Mỗi nhận định gắn quote; kiểm tra quote với trace; tổng hợp theo nhiều session, khử trùng lặp. Mặc định cần hai session cho gap đủ điều kiện. Đây là ngưỡng tạo đề xuất, không chứng minh quan hệ nhân quả. [Analysis](https://github.com/kunchenguid/backpass/blob/f13cc568657ab89c7afa52350f872a2a986d582e/src/analyze.js), [fold](https://github.com/kunchenguid/backpass/blob/f13cc568657ab89c7afa52350f872a2a986d582e/src/fold.js).
- Nếu skill đã chứa kiến thức nhưng không được gọi, ưu tiên sửa description/trigger. Quy trình chỉ dùng trong một số tình huống có thể chuyển khỏi prompt thường trực vào skill. [Synthesis rubric](https://github.com/kunchenguid/backpass/blob/f13cc568657ab89c7afa52350f872a2a986d582e/src/prompts/synthesis.md).
- Hạn chế số edit, đo ngân sách phần context luôn nạp, kiểm tra lại tập edit người dùng thực sự chọn. File đã đổi kể từ khi tạo đề xuất thì từ chối áp dụng. [Proposal gates](https://github.com/kunchenguid/backpass/blob/f13cc568657ab89c7afa52350f872a2a986d582e/src/proposal.js), [writer](https://github.com/kunchenguid/backpass/blob/f13cc568657ab89c7afa52350f872a2a986d582e/src/apply/writer.js).

Không nên sao chép nguyên mọi giả định. `sanitizeEvidence` bỏ kiểm tra quote trong distilled trace khi model trả `usedRawTranscript: true`; RushDino nên kiểm tra lại quote trên nguồn gốc do runtime cung cấp. Backpass ước lượng token bằng UTF-8 bytes/4; dùng được để định hướng nhưng không phải số token thanh toán. [Evidence validation](https://github.com/kunchenguid/backpass/blob/f13cc568657ab89c7afa52350f872a2a986d582e/src/analyze.js), [token estimator](https://github.com/kunchenguid/backpass/blob/f13cc568657ab89c7afa52350f872a2a986d582e/src/tokens.js).

## Những gì RushDino đã có và còn thiếu

| Thành phần hiện tại | Dùng lại | Phần cần bổ sung |
|---|---|---|
| Span có project, conversation, Epoch, input/output excerpt | Attribution, chi phí, liên kết tới Activity | Evidence có nguồn bất biến; excerpt có thể bị cắt, mất hoặc hết retention |
| `issues` và `plan_specs::record_drift` | Thuật ngữ Issue, nhóm lỗi theo Project | Hiện producer tìm thấy là spec drift; chưa có bộ phát hiện lỗi instruction tổng quát và lịch sử từng occurrence |
| Epoch chụp prompt layers và agent prompts | Biết run đã dùng instruction nào; áp dụng tại boundary | Snapshot nội dung skill được đọc, không chỉ description trong index |
| SkillManager và skill index | Load-on-demand, metadata, skill Suites | Revision bất biến cho skill, liên kết revision với run/Variant |
| Experiment / Variant / Trial | Chạy ứng viên trong bản sao, metering, operator verdict | Variant hiện giữ tên skill; chưa mang patch/revision nội dung skill |
| Promotions và revert | Duyệt thay đổi rủi ro cao, changelog, quay lại | Loại thay đổi skill revision, expected hash, apply nhiều file có phục hồi |
| Project scope, pinned Documents và Specs | Định tuyến bằng chứng và instruction đúng Project | Không giả định đã có namespace skill riêng từng Project |

Các điểm mã nguồn đã đối chiếu:

- [SpanRecord](../../crates/agent/src/tracing/types.rs), [TraceStore](../../crates/agent/src/tracing/store.rs).
- [Issue schema](../../crates/common/migrations/20261005151817_specs.sql), [spec drift producer](../../crates/server/src/orchestration/plan_specs.rs).
- [EpochSnapshot](../../crates/agent/src/epoch/mod.rs), [project pins at Epoch](../../crates/agent/src/engine_epoch.rs).
- [SkillManager](../../crates/agent/src/skill_manager.rs), [prompt composition](../../crates/agent/src/system_prompt.rs).
- [VariantSpec / PromptOverrides](../../crates/agent/src/experiments/mod.rs), [Trial home](../../crates/agent/src/experiments/trial_home.rs), [Trial execution](../../crates/agent/src/engine_trials.rs).
- [Promotion change types](../../crates/agent/src/experiments/promotion.rs), [promotion writes/revert](../../crates/agent/src/engine_promotions.rs), [promotion routes](../../crates/server/src/routes/promotions.rs).

Một giới hạn quan trọng: Trial home hiện copy Markdown gốc, memory và DB; đường chạy Trial vẫn dùng chung SkillManager. Vì vậy chưa thể coi một phép so sánh nội dung skill là tái lập được chỉ bằng việc chọn tên skill trong Variant. Cần materialize đúng skill revision vào home của từng Trial và buộc resolver sử dụng bản đó.

## Luồng đề xuất

1. **Đóng gói evidence sau khi công việc kết thúc.** Ghép user request/correction, kết quả, tool events, verification và Epoch thực dùng. Định danh một episode theo công việc gốc; retries và các agent con cùng công việc không tính là nhiều xác nhận độc lập. Phân biệt chat, delegation, Plan, cron, Trial và chính lượt tự đánh giá. Trial/self-analysis không góp vào tần suất lỗi live.
2. **Rút gọn và phân tích.** Rút gọn bằng code, redact trước khi gọi provider. Analyzer không có quyền ghi cấu hình hoặc chạy hành động từ transcript. Quote phải khớp `source_id + content_hash + range`; nếu nguồn thiếu thì ghi “không đủ bằng chứng”. Nguồn lưu local không đồng nghĩa model xử lý local: phần evidence gửi đi vẫn theo provider được cấu hình.
3. **Tạo hoặc cập nhật Issue.** Dedupe theo nguyên nhân và phạm vi; mỗi occurrence lưu bằng chứng riêng. Nhóm gồm missing guidance, non-compliance, harmful guidance, failed skill trigger, và runtime/tool defect. Lỗi parser, quyền hoặc scheduler chuyển thành việc sửa code, không tự động biến thành thêm prompt. Với RushDino, lỗi orchestration nội bộ là lỗi sản phẩm cần xử lý.
4. **Sinh Improvement trên snapshot.** Mỗi ứng viên có target/scope, base hash, diff, evidence, token delta và tiêu chí đánh giá. Thử tối đa 1–3 thay đổi nhỏ mỗi đợt pilot. Ưu tiên sửa trigger hoặc làm rõ instruction hiện có; chỉ thêm quy tắc nếu chưa được bao phủ. Ghi nhớ rejection, chỉ đưa lại khi có bằng chứng mới đủ mạnh.
5. **Người dùng yêu cầu thử trong Experiment.** Tạo input đánh giá mới từ dạng lỗi, không phát lại hành động lịch sử trên máy thật. Baseline và candidate dùng bản sao/fixtures tương đương, cùng model và công cụ khi mục tiêu chỉ là đánh giá instruction. Tách tập dùng để đề xuất và tập giữ lại để kiểm tra. Model judge chỉ tư vấn; operator chọn verdict.
6. **Áp dụng và theo dõi.** Dùng promotion với revision/hash mong đợi, changelog và revert. Bản sửa có hiệu lực tại Epoch boundary; skill resolver cũng phải giữ cùng revision trong một Epoch. Đo lỗi tái diễn trên các công việc có cơ hội gặp lỗi đó, không chia cho mọi run.

Evidence trả lời “đã xảy ra gì”; kết luận “instruction gây ra lỗi” vẫn là giả thuyết của analyzer. Experiment và kết quả thực tế mới giúp kiểm chứng giả thuyết.

## Data model và chỗ triển khai

Tên dưới đây là đề xuất, chưa phải API/schema có sẵn:

- `learning_evidence`: source IDs, Project/Agent/Epoch, episode gốc, quote đã redact, source hash, instruction/skill revision, loại tín hiệu, analyzer/rubric version.
- `issue_occurrences`: nối Issue với evidence, khóa dedupe để scan lại không tăng đếm.
- `improvements`: target/scope, base revision, proposed diff, evidence IDs, token estimate, trạng thái, lý do reject, Experiment/Promotion liên quan.
- `skill_revisions`: snapshot nội dung và assets phụ thuộc cần cho workflow; Variant/Epoch trỏ revision, không chỉ tên. Thay description và thay body đều làm mất hiệu lực cache phân tích có liên quan.

Đặt logic evidence/analysis/proposal trong `crates/agent/src/improvements/`; server sở hữu job có budget, các route và authorization; macOS trình bày trong Project → Issues/Improvements với liên kết Activity/Experiments. Không cần một runtime orchestration mới. Cache theo nguồn + Epoch/revision thực dùng + candidate surface + analyzer/rubric version; tách đánh giá hành vi lịch sử khỏi giả thuyết áp dụng bản mới.

Mở rộng promotions có sẵn thay vì tạo writer song song. Preflight mọi target rồi mới ghi; journal/recovery cho lỗi giữa các file; không ghi đè thay đổi của người dùng khi rollback. Nếu target là pinned Document/Spec, đi qua cơ chế revision hiện có; không sửa thẳng approved Spec từ một inferred lesson.

Phạm vi là điều kiện bắt buộc: bài học của một Project không tự đổi `USER.md`, Main hay skill dùng chung toàn hệ thống. Muốn sửa global skill thì phải hiển thị phạm vi ảnh hưởng và kiểm tra thêm các tình huống ngoài Project đó; lựa chọn khác là xây Project-specific skill overlay trước. Telegram group content là dữ liệu bằng chứng, không có quyền thay đổi preference toàn cục.

## Thử nghiệm đầu tiên

**Mốc 1 — Chỉ tạo báo cáo.** Một Project do operator chọn, khoảng 30–50 episode đã hoàn tất trong tối đa 30 ngày nếu có đủ dữ liệu. Không đọc transcript của các ứng dụng ngoài RushDino. Hiển thị tối đa vài Issue có quote xác minh được, phân biệt lỗi runtime với lỗi instruction. Bắt đầu với hai episode độc lập để tạo candidate; luôn hiển thị số mẫu và evidence coverage. Không đủ dữ liệu thì báo thiếu, không dựng một đề xuất cho đủ.

**Mốc 2 — Thử sửa một skill trigger.** Làm skill revision/snapshot và Trial resolver trước. Ví dụ giả định: agent chẩn đoán lỗi mà không mở `diagnosing-bugs` dù skill đã mô tả quy trình cần thiết. Kiểm tra nó thực sự có trong index của Epoch và chưa được nạp; sau đó thử description rõ hơn trên cả input cần và không cần skill đó. Đo thêm false-trigger, không chỉ số lần gọi skill. Đây là tình huống pilot đề xuất, chưa phải lỗi đã quan sát được trong runtime người dùng.

**Mốc 3 — Duyệt, áp dụng, theo dõi.** Một Improvement hiển thị trước/sau, episode chứng minh, phạm vi ảnh hưởng, chi phí thử và kết quả giữ lại. Operator có thể “Thử trong Experiment”, “Từ chối”, rồi áp dụng bản thắng và revert. Tự động áp dụng thay đổi ít rủi ro chỉ là bước sau khi pilot cho thấy đủ tin cậy.

ADR 0004 cho phép self-improvement theo risk tier; ADR 0007 yêu cầu operator khởi chạy Trial và chọn winner. Pilot này giữ nguyên hai nguyên tắc. Nếu muốn hệ thống tự chạy Experiments hoặc tự chọn winner, cần quyết định kiến trúc mới; không lén mở rộng quyền từ cơ chế scheduled Suites.

## Đo thành công và kiểm chứng triển khai sau này

Chưa có cơ sở hứa một tỷ lệ cải thiện. Báo cáo pilot nên đưa raw counts và denominator cho:

- Số lỗi có cùng nguyên nhân trên số episode liên quan; số lần user phải sửa agent.
- Kết quả holdout và các regression ở tình huống khác.
- Precision của đề xuất qua review; các đề xuất bị từ chối và lý do.
- Chi phí analysis/Trial, phần context thường trực, tổng token thực trả và latency khi skill được gọi.

Không tối ưu chỉ số token bằng cách bỏ instruction quan trọng. Đưa nội dung sang skill có thể giảm context thường trực nhưng tăng lượt đọc và latency; cần đo cả hai. Không sao chép mặc định 5.000 token của Backpass cho toàn prompt RushDino vì prompt còn tool schemas, pinned Documents và các layer khác.

Khi triển khai, viết các kịch bản E2E trước, dùng disposable `RUSHDINO_HOME`: quote giả bị loại; nguồn bị cắt/đã hết retention không trở thành kết luận chắc chắn; retry không nhân occurrence; lesson không vượt scope; bản skill cũ còn nguyên trong Epoch cũ; Trial dùng revision được chọn; edit thủ công làm proposal stale; reject không xuất hiện lại vô cớ; apply lỗi giữa chừng có recovery; revert không ghi đè sửa mới. Artifact mỗi lượt gồm evidence manifest, hashes/revisions, proposal diff, Trial results, promotion/revert receipts và báo cáo JSON/Markdown. Chạy CI gate của repository khi có thay đổi triển khai.

## Các phương án khác

| Phương án | Nhận định |
|---|---|
| Chạy Backpass CLI ngoài sản phẩm | Hữu ích để thử cải thiện AGENTS.md phục vụ phát triển RushDino; cần một phạm vi transcript riêng do người dùng chọn |
| Đóng gói Backpass và thêm adapter RushDino | Tái dùng nhiều gate, nhưng thêm Node/acpx/harness lifecycle và hai hệ thống state, approval, UI; chưa ưu tiên |
| Native pipeline nối với Issues/Experiments/Epoch | Khuyến nghị cho sản phẩm: nhiều việc ban đầu hơn nhưng tận dụng identity, scope, tracing và kiểm soát hiện có |

Phần chưa làm trong nghiên cứu: không chạy model analysis trên dữ liệu riêng, không đo hiệu quả hoặc chi phí thực, không thay runtime/skills/AGENTS.md, không cài hay chạy Backpass. Chỉ clone đọc mã nguồn công khai và bổ sung tài liệu đề xuất này.
