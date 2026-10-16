# Áp dụng cơ chế sgrep cho tìm kiếm trong RushDino

Ngày khảo sát: 2026-10-16. Trạng thái: nghiên cứu và đề xuất, chưa triển khai.
Đối chiếu working tree RushDino tại HEAD `101c66bd553a1d62a0726a791ff566f3ff5d3196`,
có nhiều thay đổi đang phát triển. Các nhận xét về RushDino dựa trên file hiện
tại, không khẳng định HEAD đã chứa toàn bộ hành vi đó.

## Khuyến nghị

Áp dụng theo ba bước: tối ưu scanner regex hiện tại; thử xếp hạng đoạn khớp theo
ý định; chỉ xây semantic discovery toàn kho nếu đo được thiếu sót về recall.
Giữ `grep(pattern)` là tìm kiếm chính xác. Câu hỏi tự nhiên cần một contract
riêng hoặc tùy chọn xếp hạng rõ ràng, vì kết quả gần nghĩa không chứng minh có
regex match.

Hai mục tiêu phải đo riêng: giảm thời gian/I/O/RSS của một lần tìm kiếm, và giảm
số lượt tìm cùng lượng source gửi vào LLM để giải quyết công việc. Semantic
ranking có thể giúp mục tiêu thứ hai dù mỗi lần gọi chậm hơn.

## Cơ chế sgrep đã đối chiếu

Upstream khảo sát: commit
[`dde0c13c8d6081f9c6d6d1d33580eebf1034aecf`](https://github.com/context-dot-dev/sgrep/commit/dde0c13c8d6081f9c6d6d1d33580eebf1034aecf).
Package `sgrep` 0.3.0, Rust tối thiểu 1.90, MIT; source là CLI với private
modules, chưa có public library API để thêm dependency rồi gọi trực tiếp.
[Cargo.toml](https://github.com/context-dot-dev/sgrep/blob/dde0c13c8d6081f9c6d6d1d33580eebf1034aecf/Cargo.toml)

Pipeline: `rg --files` → passages → lexical + semantic → hợp candidates → rank
→ loại đoạn bị bao chứa → trả path/line/source. Static embedding tra vector
token, lấy trung bình rồi chuẩn hóa thành 256 chiều; không chạy transformer mỗi
query. Model code là Potion Code 16M v2, prose dùng Potion Base 8M. Candidates
được embed cùng path. Ranking hợp top 200 BM25, top 200 semantic và exact
identifiers; dùng min-max normalization rồi `0.25 * lexical + 0.75 * semantic`.
Exact identifier case-sensitive đứng trước fused score. Trung bình token mất
thứ tự; score tương đối không phải confidence. Đây là các heuristic cần đo lại
trên corpus RushDino.
[Embedding và ranking](https://github.com/context-dot-dev/sgrep/blob/dde0c13c8d6081f9c6d6d1d33580eebf1034aecf/src/main.rs)

Code chunking dùng Tree-sitter cho Rust, Python, C/C++, C#, Go, Java, JS/JSX và
TS/TSX; đoạn mục tiêu khoảng 2.048 ký tự, quy về ranh giới dòng. File nhỏ không
cần parser; extension khác dùng text splitting của Chonkie. Chunk theo syntax
giúp đoạn trả về có thêm cấu trúc, nhưng không bảo đảm luôn chứa trọn function
lớn. Parser assets có thể phát sinh tải xuống lúc dùng lần đầu.
[Splitter](https://github.com/context-dot-dev/sgrep/blob/dde0c13c8d6081f9c6d6d1d33580eebf1034aecf/src/splitter.rs)

Index mmap chứa passages, postings và vectors. Manifest hash nội dung từng file
trước lookup và kiểm tra lại trước trả kết quả; mismatch làm rebuild scope.
Model/tokenizer hashes cũng tham gia validation. Warm query vẫn đọc/hash source
và scan vectors; không phải ANN hay incremental update từng file. Ghi index qua
temporary file rồi publish atomic.
[Index](https://github.com/context-dot-dev/sgrep/blob/dde0c13c8d6081f9c6d6d1d33580eebf1034aecf/src/index.rs)

Cache index mặc định 256 MiB, tối đa 128 entries, hết hạn sau 30 ngày; assets
model/parser có lifecycle riêng. Model assets được pin revision/hash; offline
cache miss vẫn có thể lỗi. Ngân sách này không phải giới hạn tổng RAM hoặc tổng
dung lượng model. Index chứa bản sao source, cần quản lý như dữ liệu Project.
[Cache](https://github.com/context-dot-dev/sgrep/blob/dde0c13c8d6081f9c6d6d1d33580eebf1034aecf/src/cache.rs)

`--stdin` nhận các block `match/context` của `rg --json`, kiểm tra canonical
path nằm trong root và đối chiếu dòng với source hiện tại. Nó chỉ rerank các
đoạn đầu vào, không mở rộng discovery và không dùng persistent index. `--rg-json`
là đường khác: bổ sung đoạn vào corpus scan, không đồng nghĩa pipe-only.
[Parser đầu vào](https://github.com/context-dot-dev/sgrep/blob/dde0c13c8d6081f9c6d6d1d33580eebf1034aecf/src/rg_input.rs),
[README](https://github.com/context-dot-dev/sgrep/blob/dde0c13c8d6081f9c6d6d1d33580eebf1034aecf/README.md)

Benchmark upstream báo pipe giảm 21,3% LLM API cost, giải 70/100 so với 68/100
lượt ripgrep. Mẫu là 50 task chạy hai lần; khoảng tin cậy chênh lệch accuracy
−3 đến +8 điểm phần trăm, chưa chứng minh accuracy tốt hơn. Không có ablation
cùng output length. Latency dùng model/index warm; không đại diện download,
build đầu tiên hay sau edit. Vì vậy không chuyển con số này thành cam kết cho
RushDino hoặc tốc độ grep. Full-suite đo commit `0fbe8e5`; SWE-bench đóng băng
`b144e7b5711b2e8bc29125d6cf96c51170505d96`, khác commit source khảo sát ở trên.
[Phương pháp và giới hạn benchmark](https://github.com/context-dot-dev/sgrep/blob/dde0c13c8d6081f9c6d6d1d33580eebf1034aecf/benchmarks/README.md)

## Hiện trạng RushDino

| Đường gọi | Hành vi đã đọc trong source | Ý nghĩa khi tích hợp |
| --- | --- | --- |
| [`grep`](../../crates/agent/src/tools/grep_search.rs) | Rust regex, WalkDir, ba mode `files/content/count`, workspace override | Đây là mục tiêu tối ưu scanner trực tiếp |
| [`files.search`](../../crates/server/src/commands/files.rs) | Tìm chuỗi literal, mỗi occurrence có line/column/digest; phân trang theo snapshot; WorkspaceRoot; chạy scan trong blocking worker | Không thay bằng semantic ranking mà giữ nguyên version 1 |
| [`library_search`](../../crates/agent/src/library/mod.rs) | Refresh index theo Project, FTS5/BM25 lấy `limit * 3`, Jev tùy chọn để rerank, rồi truncate | Đã có retrieval/ranking riêng; cần baseline riêng trước khi thay Jev |
| Coding agents ngoài | [Claude Code](../../crates/server/src/coding_agents/claude_code.rs) và [Pi](../../crates/server/src/coding_agents/pi.rs) có bộ công cụ tìm kiếm của chúng | Sửa Rust `GrepSearchTool` không tự thay `Grep`/`grep` của các process này |

`grep` được bọc bằng `CommandTaskGate` rồi `LibraryGuard` trong
[`engine_deps.rs`](../../crates/agent/src/engine_deps.rs). Command task bị từ chối
dùng legacy file tools và phải đi qua `files.*`; Library guard kiểm tra quyền
truy cập Library của Project. Tích hợp mới phải giữ các lớp này. Tên tool mới
không tự được bảo vệ: `LibraryGuard::walks()` hiện chỉ nhận `glob` và `grep`.
Nguồn: [command gate](../../crates/agent/src/tools/command.rs),
[Library guard](../../crates/agent/src/tools/library_guard.rs).

Các chi phí và bất cập thấy trực tiếp trong `grep_search.rs`:

- `execute` gọi `fs::read` toàn bộ file chỉ để kiểm tra NUL trong 512 byte đầu;
  sau đó `search_file` mở lại và gom toàn bộ dòng thành `Vec<String>`. Một file
  text thường bị đọc hai lần và tạo allocation theo từng dòng trước khi biết
  đã đủ kết quả.
- Cả `files` và `count` vẫn tạo `GrepMatch`, clone text/context dù output không
  cần. Scan đồng bộ nằm trong `async fn`; tool không override timeout mặc định.
- `maxResults` thực tế là ngân sách số dòng khớp trên toàn lượt quét, kể cả mode
  `files`. File đầu có 50 dòng khớp có thể dùng hết ngân sách mặc định và chỉ trả
  một filename. `count` có thể là số đã đếm trước khi chạm cap, không phải tổng
  đầy đủ. Không có cờ báo cắt ngắn.
- Walker chỉ có danh sách tên bỏ qua cố định; không đọc `.gitignore`, và glob
  được áp dụng lên basename. Bật mặc định ignore rules hoặc đổi sang path glob
  sẽ thay đổi tập kết quả, không chỉ thay hiệu năng.
- Lỗi đọc/UTF-8 trong `lines().map_while(Result::ok)` có thể khiến chỉ phần đầu
  file được xét mà không có thông báo. Kiểm tra NUL 512 byte không bảo đảm toàn
  file là text. Các hành vi này cần contract rõ trước khi đổi scanner.

Đây là kết luận từ source, chưa phải kết quả profiling. Chưa có số đo cho phép
khẳng định tăng tốc bao nhiêu lần.

## Thiết kế áp dụng đề xuất

### Bước 1: scanner chính xác, ít allocation

Ưu tiên một lượt đọc buffered, giữ context trước bằng ring buffer và thu đủ
context sau khi đạt match cap. Với `files/count`, tránh giữ text/context nhưng
vẫn duy trì ngân sách dòng khớp hiện hành. Dừng ngay match đầu ở mode `files`
chỉ hợp lệ sau khi chủ động đổi contract `maxResults` sang số file; không đưa
thay đổi đó vào một refactor hiệu năng âm thầm.

Có hai ứng viên cần đo: scanner streaming dùng dependency hiện có, hoặc
`grep-searcher` + `grep-regex` của ripgrep. API `Searcher`/`Sink` hỗ trợ đọc,
match, context và binary detection; dùng API Rust tránh phải phụ thuộc binary
`rg` cho đường mặc định. Ưu tiên ứng viên đơn giản nhất đạt compatibility và
performance gate. [Tài liệu grep-searcher](https://docs.rs/grep-searcher/0.1.17/grep_searcher/)

Chuyển scan ra blocking worker, giới hạn số scan đồng thời và truyền context đã
resolve từ task vào worker. Cần cancellation/deadline được kiểm tra giữa các
file/buffer; `spawn_blocking` đã chạy không bị dừng chỉ bằng abort handle hoặc
timeout future. Không để việc cancel trả về trong khi worker vẫn quét vô hạn.
[Tài liệu Tokio](https://docs.rs/tokio/latest/tokio/task/fn.spawn_blocking.html)

Giữ traversal/hidden/glob mặc định trong bước đầu. Nếu thêm chế độ tuân thủ
ignore rules, dùng tùy chọn rõ ràng và test riêng; `ignore::WalkBuilder` mặc định
đã bật hidden/ignore/gitignore nên không thể thay WalkDir trực tiếp mà coi là
tương thích. [Tài liệu ignore](https://docs.rs/ignore/0.4.33/ignore/struct.WalkBuilder.html)

### Bước 2: thử rerank có chủ đích

Đề xuất thí nghiệm `grep` có `rankQuery` tùy chọn, ban đầu chỉ hỗ trợ
`outputMode: content`. Không có `rankQuery` thì giữ nguyên regex contract và JSON
cũ. Ví dụ schema đề xuất, chưa phải API có sẵn:

```json
{
  "pattern": "reserve|settle|release",
  "path": "crates/agent/src/spend",
  "outputMode": "content",
  "rankQuery": "release reserved budget when a run fails",
  "maxResults": 10
}
```

Tạo candidates từ regex và context đã được phép đọc; gộp vùng trùng, giữ
match anchors và digest. Sau đó embed/rank candidates và trả các đoạn cần thiết.
Tách `candidateLimit` nội bộ khỏi số đoạn output: rerank trên đúng 10 kết quả
đầu theo thứ tự filesystem không giải quyết được việc bỏ sót đoạn tốt ở cuối.
Mọi cap về số file, byte, candidates và output phải có metadata báo cắt ngắn
trong contract mới; không gọi tập candidate bị cắt là toàn bộ repository.

Prototype dùng CLI sgrep pin commit để đối chiếu upstream, chạy argv trực tiếp
với cwd cố định, stdin JSON có cấu trúc và giới hạn output/thời gian. Production
chỉ chọn CLI hay trích core Rust sau khi đo startup/RSS và chốt dependency
lifecycle. Nếu trích source MIT, giữ attribution/license và test tương thích.

Lỗi model hoặc thiếu assets offline có thể fallback về các regex candidates
với `rankingApplied: false` và lý do; không trả điểm giả. Regex không có match
thì vẫn không có kết quả: pipe rerank không thể tìm đoạn chưa vào candidate set.
Đọc lại và xác minh source trước khi trả; nếu thay đổi giữa chừng, retry có giới
hạn hoặc báo stale, không trả line number cũ như evidence hiện hành.

### Bước 3: discovery theo ý nghĩa, nếu cần

Nếu benchmark cho thấy regex candidates bỏ sót mục tiêu, đề xuất `code_search`
riêng với `query`, root/glob và giới hạn đoạn. Kết hợp lexical và semantic
retrieval, chunk theo syntax khi có parser, giữ identifier chính xác và loại
đoạn bị bao chứa. Không tự suy đoán một `pattern` regex là câu tự nhiên.

Quyền đọc phải được kiểm tra trước khi mở/index source, không chỉ filter output.
Cache key cần canonical workspace + Project/scope + policy/filter version +
model/tokenizer/chunker revision + content digest. Chia sẻ immutable model có
thể hợp lý; không chia sẻ đoạn source giữa scope chỉ vì path giống nhau. Khi
worktree bị xóa, Project unlink hoặc quyền đổi, phải vô hiệu hóa cache tương ứng.

Ưu tiên incremental chunks theo content hash thay vì rebuild toàn scope mỗi
lần sửa file. Giới hạn bytes/TTL cho source cache, chống rebuild trùng khi query
đồng thời, ghi cache atomic và kiểm tra freshness trước output. Đây là thiết kế
đề xuất cho RushDino, không phải tuyên bố upstream đã làm incremental indexing.

[`ADR 0009`](../adr/0009-project-library-search-with-fts5.md) hiện hoãn vector
index cho Library đến khi lexical recall được chứng minh là chưa đủ. Nghiên cứu
này chưa tạo bằng chứng để đảo quyết định đó. Đánh giá static local ranker thay
Jev là thí nghiệm riêng vì scope, corpus và candidate granularity khác code grep.

## Kế hoạch kiểm chứng trước khi triển khai

Đóng băng corpus RushDino gồm Rust, TS/TSX, Markdown và fixture file lớn; ghi
revision lẫn manifest hash của working tree. Tạo bộ query và target file/line
được kiểm tra thủ công trước khi điều chỉnh ranking. Có query identifier,
regex, intent tiếng Anh và intent tiếng Việt riêng; chưa có bằng chứng model
upstream tốt với tiếng Việt.

So sánh: scanner hiện tại; scanner streaming; regex + BM25 đơn thuần; regex +
static hybrid rerank; full discovery. Giữ cùng candidate/output token budget
cho các ablation phù hợp, tránh quy toàn bộ lợi ích của output ngắn hơn cho model.
Đo cả chất lượng theo số đoạn lẫn theo cùng ngân sách source token.

| Nhóm kiểm chứng | Điều kiện nghiệm thu đề xuất |
| --- | --- |
| Exact compatibility | Fixture regex/case/glob/context/line number/CRLF/EOF/limit/error/binary trả đúng contract; mọi thay đổi semantics có version hoặc tùy chọn riêng |
| Scope | Project A không đọc/index source Project B; command task không bypass `files.*`; workspace override, symlink và đường dẫn đổi lúc đọc không mở rộng quyền |
| Resource | Giới hạn concurrency, long line/file lớn, cancel và deadline có hiệu lực; RSS không tăng tuyến tính theo toàn bộ file chỉ để trả vài match |
| Freshness | Sửa/xóa/rename file, đổi ignore, đổi model, corrupt cache và concurrent rebuild không trả evidence cũ |
| Retrieval | Recall@10 và MRR; coverage target function trong budget token; exact identifier không bị loại vì semantic score |
| Latency | p50/p95 warm, cold index với assets có sẵn, lần đầu tải assets, sau edit; ghi RSS, CPU, bytes đọc và cache size |
| Agent outcome | Tỷ lệ hoàn thành cùng tập task, số tool calls, source/output tokens, tổng token/cost có cache; không chỉ đo một search nhanh |

Gate ban đầu: 100% compatibility trên các contract được giữ; không rò scope;
scanner mới không hồi quy p95 quá 10% trên nhóm query đại diện. Chỉ bật rerank
mặc định nếu paired evaluation giảm token hoặc tăng retrieval quality mà tỷ lệ
hoàn thành không giảm quá biên đã định trước. Đây là mục tiêu thí nghiệm, không
phải kết quả đã đạt. Chốt SLO tuyệt đối sau baseline trên máy mục tiêu.

File dự kiến khi thực hiện: `grep_search.rs` và sibling `grep_search_tests.rs`;
`engine_deps.rs`/tool guards nếu có tool mới; module ranker riêng khi cần. Đường
command cần contract/catalog/tests riêng nếu bổ sung semantic capability, không
đổi `files.search` v1 tại chỗ. Nếu thêm dependency, chạy Hakari theo
[development procedures](../agents/development.md); cập nhật tech debt khi thực
sự xử lý gap, ADR khi đổi kiến trúc/index.

Khi triển khai: viết test hành vi trước, E2E với disposable `RUSHDINO_HOME` và
lưu JSON receipts; chạy benchmark trước/sau bằng `scripts/benchmark.py` cùng
retrieval harness chuyên biệt. Sau ba workspace checks, rebuild/restart các
dịch vụ bị ảnh hưởng và xác nhận health theo hướng dẫn repository.

## Phạm vi kiểm chứng lần nghiên cứu này

Đã đọc mã nguồn và tài liệu; chưa cài sgrep/model, chưa chạy benchmark retrieval,
chưa sửa implementation, dependency, schema hoặc cấu hình dịch vụ. Không có
dịch vụ bị ảnh hưởng để rebuild/restart. `CONTEXT.md` được hướng dẫn repo nhắc
đến nhưng không có trong checkout; dùng ARCHITECTURE và ADR/source hiện có.

Đã thử `cargo check --workspace`, `cargo clippy --workspace -- -D warnings` và
`cargo test --workspace`. Cả ba dừng trước khi compile bởi
`sccache: Operation not permitted (os error 1)` trong sandbox; không ghi nhận
chúng là pass. Những lệnh này cũng không thay thế benchmark hoặc kiểm chứng
tích hợp semantic search sau này.

Các liên kết file nội bộ trong tài liệu đã được kiểm tra tồn tại; kiểm tra
whitespace của file mới không phát hiện lỗi.
