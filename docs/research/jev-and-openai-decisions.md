# Jev và OpenAI Decisions trong RushDino

Đối chiếu ngày 10/12/2026. Bot đang trò chuyện có đủ ngữ cảnh để nhận ra một lời dặn lâu dài và gọi tool `memory` với action `remember_instruction` ngay trong lượt đó. Bot chọn phạm vi dựa trên lời người dùng. Runtime kiểm tra trích dẫn với tin nhắn gốc, gắn lời dặn riêng với đúng bot đang chat và bỏ qua chấm telemetry cho lần gọi tool này. Việc phù hợp nhất cho một bộ đánh giá độc lập là kiểm tra kết quả sau lượt hoặc trong Dreaming, khi đã có cả yêu cầu, đầu ra và bằng chứng để đối chiếu.

## Những chỗ đáng dùng Jev

Dreaming dùng được ngay với model của bot. Khi có kết nối, RushDino tự chọn Jev trước, sau đó thử OpenAI Decisions rồi mới dùng model của bot. Nếu chưa chấm được một mục, Dreaming lưu lại mục đó và tiếp tục với các mục độc lập. Cờ `agent.jev` vẫn điều khiển Jev cho telemetry tool. [Chọn bộ chấm](../../crates/agent/src/dreaming/judge.rs) · [Kết nối dịch vụ](../../crates/server/src/provider_runtime/mod.rs)

| Quyết định | Bằng chứng và giá trị | Cách dùng trong RushDino |
|---|---|---|
| Bản ghi mới có giữ đúng ý nguồn? | So văn bản đề xuất với các đoạn nguồn. Lỗi quan trọng là đổi phủ định, thời hạn, người áp dụng hoặc biến một ngoại lệ thành quy tắc chung. | Ưu tiên cao nhất. Dreaming đã gọi phép kiểm tra này khi hợp nhất, tách hoặc viết lại ghi nhớ. Khi chưa chấm được, giữ bản cũ và lưu đề xuất để thử lại ở lượt sau. [Kiểm tra độ trung thành](../../crates/agent/src/dreaming/consolidate/guards.rs) |
| Quy tắc học được có tác dụng? | Mỗi mẫu có một quy tắc, yêu cầu và câu trả lời. Chấm riêng hai câu hỏi “có dịp áp dụng?” và “bot có làm theo?”. Dùng lần người dùng sửa lại và kết quả thực tế để đánh giá tác hại. | Giữ đánh giá độc lập với bot đã tạo câu trả lời. RushDino đã có phép so với nhãn người dùng và cơ chế dừng nhận quy tắc mới khi độ đồng thuận thấp. [Đo Guidance](../../crates/agent/src/dreaming/measure.rs) |
| Phản hồi nào đáng đọc kỹ? | Trong các lượt chưa xử lý, chọn lời sửa, lời phủ định hoặc việc người dùng phải yêu cầu lại. Mục tiêu là giảm số lượt cần gọi mô hình trích xuất. | Sau bước chọn lượt, mô hình hội thoại trích xuất quan sát. Jev đối chiếu lại với câu gốc trước khi gán thông tin đó cho người dùng. Đo riêng tỷ lệ bỏ sót phản hồi có ích, nhất là tiếng Việt. Việc bỏ sót có chi phí khác với việc đọc thừa một lượt. [Thu thập phản hồi](../../crates/agent/src/dreaming/gather.rs) |
| Tool call có giúp giải quyết việc? | Đã có yêu cầu, tên tool, tham số và kết quả. Một lần tìm kiếm không thấy gì vẫn có thể là bằng chứng có ích. | Chấm nền ba tiêu chí gồm chọn đúng tool, tham số đúng ý và kết quả hữu ích. Đây là nơi đầu tiên để so hai nhà cung cấp vì thay bộ chấm ở đây không sửa bộ nhớ của bot. [Telemetry hiện tại](../../crates/agent/src/tool_call_metrics.rs) |
| Tiến triển của heartbeat có đáng báo? | So trạng thái lần trước, bằng chứng mới và điều kiện người dùng muốn được thông báo. Ví dụ, ticket đổi người phụ trách trong khi người dùng chỉ muốn biết khi build xanh. | Đây là thử nghiệm đề xuất. Runtime có thể loại những lần kiểm tra trùng bằng mã. Chỉ thử bộ chấm trên phần diễn giải còn mơ hồ, ban đầu ghi kết quả để so với quyết định thực tế. [Kiến trúc heartbeat](heartbeat-architecture.md) |

FTS5/BM25 đã xử lý việc tìm lại Memory. Chỉ nên thử xếp hạng lại một danh sách ngắn nếu có tập truy vấn chứng minh kết quả cần tìm thường rơi ngoài nhóm đầu. Tính hợp lệ của nguồn lời dặn, phạm vi bot/team và chống ghi trùng đều kiểm tra được bằng dữ liệu do runtime nắm giữ. [Truy vấn Memory](../../crates/agent/src/dreaming/records/queries.rs)

## Có thể thay bằng OpenAI Decisions không?

**Có, đối với các phép chấm đang dùng.** OpenAI cung cấp `POST /v1/decisions` với model `gpt-6-luna`. Các phép chấm đang hoạt động của RushDino chủ yếu cần xác suất đúng/sai. Jev trả kết quả dạng `noul`. OpenAI dùng `predicate` và trả `probability`. Cả hai cũng hỗ trợ phân loại và chấm theo thang có thứ tự. [OpenAI Decisions](https://developers.openai.com/api/docs/guides/decisions) · [Các loại câu hỏi của TypeSafe](https://docs.typesafe.ai/primitives)

| Phần tích hợp | Jev hiện tại | Adapter OpenAI trong Dreaming |
|---|---|---|
| Bằng chứng | `state` chứa dữ liệu của lượt | Đưa cùng dữ liệu vào `input` bằng phần `input_json` trong message `user`. |
| Câu hỏi | Map theo tên, `type: noul`, tiêu chí đúng/sai | Danh sách câu hỏi `predicate`, mỗi câu có `name` và chỉ dẫn chứa cùng tiêu chí. Có thể gửi ba tiêu chí cho một tool call trong một request. |
| Câu trả lời | Đọc `answers[name].noul` | Ghép phần tử trong `answers` theo tên, kiểm tra kiểu và xác suất. `refusal`, thiếu kết quả, timeout hoặc lỗi không được chuyển thành điểm 0. |
| Xác thực, chi phí | TypeSafe API key và số liệu sử dụng riêng | OpenAI API key có quyền dùng endpoint, theo dõi provider/model và usage riêng. Một phiên chat OAuth của RushDino chưa chứng minh có quyền gọi endpoint này. |

Ví dụ request để thử xem bản tóm tắt có giữ đúng thời hạn trong lời người dùng. Với dữ liệu bên dưới, nhãn mong đợi là sai. Client đọc xác suất ở câu trả lời có tên `faithful`. [Cấu trúc request và response](https://developers.openai.com/api/reference/resources/decisions/methods/create)

```json
{
  "model": "gpt-6-luna",
  "input": [{
    "role": "user",
    "content": [{
      "type": "input_json",
      "data": {"source": "Dùng tiếng Anh cho báo cáo này.", "candidate": "Luôn dùng tiếng Anh."}
    }]
  }],
  "questions": [{
    "name": "faithful",
    "type": "predicate",
    "instructions": "Does the candidate preserve the source's meaning, scope and time qualifiers?"
  }]
}
```

Giá công bố cho một triệu token đầu vào là **0,042 USD với Jev** và **0,10 USD với OpenAI Decisions** cho đầu vào chuẩn chưa cache. Ví dụ, 10.000 lần chấm, giả sử mỗi bên tính đúng 1.000 token đầu vào mỗi lần, tương ứng **0,42 USD** và **1,00 USD**. Tokenizer, phần mô tả câu hỏi, cache và các lần thử lại có thể làm hóa đơn thực tế khác nhau. Chưa đo chi phí hoặc độ trễ trên workload của RushDino. [Giá TypeSafe](https://typesafe.ai/pricing) · [Giá riêng cho Decisions](https://developers.openai.com/api/docs/guides/decisions#pricing-and-availability)

## Đánh giá trước khi chuyển

1. Dùng lại các câu hỏi và bằng chứng hiện có. Giữ nhãn riêng cho feedback, độ trung thành với nguồn, cơ hội áp dụng Guidance, mức tuân thủ và chất lượng tool. Lấy cả ca đúng, ca sai và ca gần giống nhau. Với tiếng Việt, cần có phủ định, trích lời người khác và các hạn từ như “lần này”, “từ nay”, “riêng em”, “cả team”.
2. Chạy hai adapter trên cùng tập có nhãn, tách các hội thoại hiệu chỉnh khỏi tập kiểm tra. Đo precision/recall theo từng nhãn, tỷ lệ chấp nhận bản ghi sai, Brier score cho xác suất, độ trễ p50/p95, chi phí mỗi nghìn quyết định và tỷ lệ thiếu điểm. Với tool telemetry, đo cả tỷ lệ hoàn tất trong thời hạn hai giây của RushDino.
3. Hiệu chỉnh ngưỡng theo từng tác vụ và từng provider. Bắt đầu với telemetry, sau đó so song song ở Dreaming trước khi cho kết quả mới quyết định ghi hoặc hoàn tác. Ngân sách và checkpoint vẫn thuộc runtime. Dùng dữ liệu tổng hợp hoặc được phép chia sẻ khi chạy với một nhà cung cấp mới.

RushDino đã có adapter Decisions cho Dreaming và các bài kiểm thử với dịch vụ giả lập. Chất lượng phân loại, chi phí và độ trễ với hội thoại thực tế vẫn cần đo theo quy trình trên. [OpenAI API reference](https://developers.openai.com/api/reference/resources/decisions/methods/create) · [Client Jev trong RushDino](../../crates/agent/src/jev.rs)
