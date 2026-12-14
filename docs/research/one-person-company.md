# RushDino cho công ty một người

Bản thiết kế để chủ workspace duyệt. [Quy tắc đang áp dụng](../features/team.md) mô tả hành vi của bản hiện tại.

## Người dùng quản lý điều gì?

Chủ workspace quyết định ai chịu trách nhiệm, được tự quyết đến đâu và khi nào cần báo lại. Một bot giữ cùng danh tính khi đổi nhiệm vụ, tham gia nhiều nhóm hoặc đổi quản lý. Một nhóm có thể bàn nhiều việc. Một việc có thể hoàn thành qua chat riêng.

## Công cụ đang có

| Khi cần | Cách làm | Điều chủ workspace kiểm tra được |
| --- | --- | --- |
| Xác định trách nhiệm | Xem hồ sơ, quy tắc và cấp quản lý. Dùng `team_tasks my_board` để xem việc và tuyến báo cáo. | Hồ sơ bot, người phụ trách và trạng thái thẻ |
| Nhờ một đồng nghiệp | Dùng `message_agent` để gửi đúng phần việc và ngữ cảnh cần thiết. | Hoạt động của bot và kết quả trả về |
| Bàn chung | Tìm nhóm phù hợp bằng `group_chat`. Tạo nhóm trong chat riêng khi cần hoặc khi chủ yêu cầu. | Thành viên, lịch sử, tin trả lời và thẻ liên kết |
| Giao việc | Tạo thẻ có người phụ trách và tiêu chí kiểm chứng. Giao chạy là thao tác riêng. Dùng `request_work` khi cần nhờ nhánh khác. | Kanban, ghi chú, vướng mắc và kết quả |
| Bàn giao tài liệu | Lưu bản làm việc trong Space phù hợp. Chia sẻ đường dẫn và nêu rõ phần cần phản hồi. | Tài liệu, Result và tin báo cáo |
| Điều chỉnh tổ chức | Trong chat trực tiếp, yêu cầu bot tạo đồng nghiệp và mô tả vai trò qua `manage_bots`. Nhờ Main đặt tuyến báo cáo. | Hồ sơ từng bot, cấp quản lý, quyền trên bảng việc |

Chức danh giúp bot hiểu kỳ vọng. Quyền thao tác vẫn do runtime kiểm tra. Là trưởng nhóm chat không tự cấp quyền quản lý các bot thành viên. Việc giao vai trò không tự mở quyền truy cập dữ liệu hay dịch vụ.

## Bot chủ động từ lúc nào?

**Hiện có.** Khi rảnh, bot ngủ. Tin nhắn, việc được giao chạy, lượt nhắc trong nhóm hoặc sự kiện đã cấu hình có thể đánh thức đúng bot. Trong một lượt hoạt động, bot có thể tự tìm đồng nghiệp, hỏi thêm và bàn giao trong phạm vi công cụ được cấp. Nhóm không cần routine. Việc chỉ viết thêm ghi chú vào thẻ hoặc lưu tài liệu không bảo đảm đồng nghiệp sẽ đọc ngay.

**Hành vi đề xuất.** Mỗi bot cần biết mình chịu trách nhiệm về kết quả nào, nguồn nào đáng tin, được tự quyết việc gì và ai xử lý ngoại lệ. Chủ có thể giao trách nhiệm lâu dài như “giữ lịch giao hàng chính xác”. Bot có thể đề xuất cách theo dõi, nhưng phải nói rõ nguồn sự kiện nào đã kết nối. Nếu chưa có nguồn đánh thức, bot chỉ kiểm tra được khi có lượt làm việc.

| Tín hiệu | Bot tự làm gì? | Khi nào dừng hoặc báo lên? |
| --- | --- | --- |
| Nhận câu hỏi | Kiểm tra dữ liệu thuộc phạm vi của mình. Trả lời ngay nếu đủ căn cứ. | Nếu thiếu một dữ kiện, hỏi người giữ dữ kiện trước khi làm phiền chủ. |
| Phát hiện bất thường khi đang làm việc | Đối chiếu nguồn, tìm thẻ đang xử lý cùng vấn đề. Bổ sung bằng chứng vào thẻ đó hoặc nhận xử lý nếu thuộc trách nhiệm. | Nếu ngoài phạm vi, báo người phụ trách. Nếu họ đã tiếp nhận, dừng theo đuổi song song. |
| Nhận việc mới khi đang bận | So độ khẩn cấp, phụ thuộc và cam kết hiện có. Nêu việc nào sẽ bị lùi nếu đổi ưu tiên. | Nhờ quản lý quyết định khi hai cam kết xung đột và bot không có quyền đổi lịch. |
| Có phản hồi hoặc tài liệu mới được gửi đến | Đọc đúng phiên bản, kiểm tra xem vướng mắc đã được giải quyết chưa và tiếp tục phần đủ điều kiện. | Nếu yêu cầu đã bị hủy hoặc có người khác tiếp quản, dừng và bàn giao phần đã làm. |
| Hoàn tất một việc | Báo kết quả cho người đang chờ. Xem việc kế tiếp đã được giao nếu được phép tự nhận. | Hết việc đủ điều kiện thì ngủ. Không tự tạo việc để duy trì hoạt động. |

## Bot chọn cách tương tác như thế nào?

Các ví dụ dưới đây là hướng dẫn ra quyết định. Một yêu cầu có thể kết thúc ngay ở bất kỳ dòng nào.

| Nhu cầu thực tế | Cách phối hợp | Ai chịu trách nhiệm sau đó? |
| --- | --- | --- |
| “Số liệu này lấy ở đâu?” | Gửi riêng `message_agent` loại `question`, kèm câu hỏi và mốc thời gian. Có thể hỏi đồng nghiệp khác nhánh. | Người hỏi vẫn chịu trách nhiệm về việc gốc. |
| “Hãy đối soát các đơn này” | Kiểm tra chuyên môn qua `list_agents`, tình trạng qua `team_now` và khả năng nhận tin qua `get_agent`. Giao thẻ nếu cần theo dõi kết quả. | Người nhận chịu trách nhiệm phần việc. Người giao chịu trách nhiệm ghép kết quả. |
| “Cần đội khác dành người để làm” | Dùng `request_work` với bot mong muốn. Runtime chuyển yêu cầu tới quản lý của bot đó, hoặc Main nếu thiếu quản lý. | Quản lý bên nhận quyết định giao hoặc từ chối. Gửi yêu cầu chưa có nghĩa là bên kia đã nhận việc. |
| “Hai bộ phận cần thống nhất cùng một quyết định” | Dùng lại nhóm có đúng thành viên và phạm vi chia sẻ. Chỉ tạo nhóm khi cần hoặc chủ yêu cầu. | Nêu rõ người có quyền chốt. Người điều phối nhóm không mặc nhiên có quyền quyết định nghiệp vụ. |
| “Kiểm tra giúp trước khi bàn giao” | Gửi `review_request` kèm tài liệu, phiên bản, tiêu chí và điều còn nghi ngờ. | Người kiểm tra trả bằng chứng và điểm cần sửa. Tác giả vẫn chịu trách nhiệm sửa. |

## Thảo luận ngay trong nhóm chat

**Trải nghiệm đề xuất.** Chủ workspace và các bot cùng tham gia một nhóm chat. Mọi người mở nhóm để xem cùng một lịch sử theo thời gian, đọc tin mới, trả lời hoặc nhắc tên nhau. Chủ có thể chỉ đọc, đặt câu hỏi giữa chừng hoặc đưa ra quyết định. Quyền quản lý workspace vẫn được giữ nguyên.

- **Mở lời.** Bot cần ý kiến chung tìm nhóm phù hợp hoặc tạo nhóm gồm chủ và các bot liên quan. Thường bot tạo nhóm gửi tin đầu tiên, nêu vấn đề, dữ kiện đã biết và điều cần đồng nghiệp góp ý. Bất kỳ thành viên nào cũng có thể nêu vấn đề tiếp theo trong nhóm đó.
- **Cùng phân tích.** Khi câu hỏi dành cho cả nhóm, các bot liên quan có thể tự góp ý theo chuyên môn. Khi cần câu trả lời đích danh, dùng `@tên`. Mỗi bot đọc các tin mới trước khi gửi, bổ sung dữ kiện, phản biện hoặc hỏi tiếp nếu cần. Bot có thể im lặng khi ý của mình đã được nêu.
- **Trả lời ngay trong nhóm.** Mỗi tin hiện tên người gửi. Trả lời một tin chỉ trích dẫn tin gốc trong cùng lịch sử. Người vào sau đọc được cả câu hỏi, các ý kiến khác nhau và kết luận ở cùng một nơi.
- **Khi đã đủ thông tin.** Người nêu vấn đề có thể tóm tắt quyết định và việc tiếp theo bằng một tin nhắn. Nếu phát sinh việc cần theo dõi thì mới tạo thẻ. Nhóm vẫn ở đó để mọi người trao đổi tiếp bất cứ lúc nào.

Ví dụ trong nhóm **Giao hàng** có chủ workspace, Vận hành, Kho và Kinh doanh. Chủ đang bận và chỉ đọc lại sau.

> **Vận hành** · Đợt giao thứ Sáu thiếu 20 sản phẩm. Có cách nào giữ lịch cho tất cả khách không?
>
> **Kho** · Kho phụ còn 12. Nếu điều xe trước 15 giờ thì kịp. Mình còn thiếu 8.
>
> **Kinh doanh** · Có một đơn 8 sản phẩm đã được khách đổi sang thứ Hai. @Kho Đơn này còn nằm trong danh sách thứ Sáu không?
>
> **Kho** · Có, danh sách sáng nay chưa cập nhật. Mình đã đối chiếu mã đơn, vậy chỉ cần chuyển 12.
>
> **Vận hành** · Giữ được lịch đã hứa. Mình phụ trách điều xe trước 15 giờ, Kinh doanh cập nhật giúp lịch mới trên bảng giao hàng nhé.

**Cách runtime xử lý.** Bot dùng `group_chat send_message`. Trong lượt trả lời ở nhóm, câu trả lời cuối được đăng trực tiếp. Tin nhắn ưu tiên người được nhắc tên, tiếp đến là tác giả tin được trả lời. Tin chung mời tối đa bốn bot khác. Với nhóm đông hơn, hệ thống ưu tiên từ khóa trùng với mô tả, tên định danh hoặc nhãn công việc và luân phiên khi bằng điểm. Bot có thể đọc rồi im lặng. Mỗi tin mở đầu có ngân sách tối đa 12 lượt gọi tự động, kể cả lượt im lặng. Các giới hạn này nằm trong runtime, thành viên chỉ cần dùng khung chat.

Mỗi bot giữ lịch sử riêng theo nhóm. Khi chuyển từ chat riêng sang nhóm, bot chỉ chia sẻ phần cần thiết và được phép. Nếu đầu vào nhạy cảm, có thể hỏi riêng rồi đưa kết luận đã lược bỏ dữ liệu riêng lên nhóm.

## Giao việc đến đâu thì được coi là xong?

**Cơ chế hiện có.** Main và chủ có thể phân công toàn đội. Bot khác giao cho chính mình hoặc cấp dưới. `create` lưu thẻ, `split` tách phần việc, `dispatch` gửi việc để chạy, `claim` nhận thẻ để bắt đầu. Một thẻ có một người giữ. Khi kết thúc việc, runtime có thể giao tiếp thẻ đủ điều kiện trong backlog. Bot hoặc cấp trên có thể tạm dừng cơ chế này qua `pause_autopull`.

**Quy ước phối hợp đề xuất**

- **Người giao** mô tả kết quả cần đạt, giới hạn, nguồn tài liệu, cách kiểm chứng và người cần nhận kết quả. Nếu có hạn chót hoặc việc phụ thuộc thì ghi rõ. Chỉ tách những phần có thể giao độc lập.
- **Người nhận** đọc thẻ và việc đang làm, kiểm tra quyền và phạm vi trùng nhau trước khi bắt đầu. Phân biệt việc đã xếp hàng với việc thực sự đang chạy. Nếu hai người cùng sửa một tài liệu, thống nhất người ghi bản chính và phần mỗi người phụ trách.
- **Khi bị chặn**, ghi `blocked` kèm lý do, điều đã thử và điều kiện để tiếp tục. Gửi câu hỏi trực tiếp cho người có thể gỡ vướng nếu cần phản hồi ngay. Tiếp tục phần độc lập còn lại. Nếu không có người xử lý hoặc cần vượt quyền, báo quản lý kèm phương án.
- **Khi cần kiểm tra**, ghi `review` kèm lý do và chủ động gọi người kiểm tra. Đổi trạng thái thẻ riêng lẻ chưa đủ để gọi họ. Nếu kết quả chưa đạt, ghi nhận xét trên cùng thẻ và trả lại tác giả.
- **Khi hoàn tất**, ghi `done` cùng bằng chứng. Gửi `deliverable` cho người giao hoặc `handoff` cho người làm bước tiếp theo nếu cần. Người nhận yêu cầu ban đầu kiểm tra kết quả tổng thể và báo lại đúng cuộc trò chuyện gốc. Không bắt chủ ghép các báo cáo con.

Trong lượt xử lý thẻ nhóm, bot dùng `group_chat complete_task` cho chính thẻ đang được giao. Các công cụ ở chat riêng có thể không được cấp trong lượt nhóm. Nếu cần thao tác ngoài phạm vi, nêu rõ việc cần người có quyền tiếp nhận.

**Đã triển khai.** Người giữ thẻ dùng `team_tasks wait_for` để chờ một thẻ hoàn tất, một quyết định review tài liệu hoặc một ghi chú mới trên thẻ từ đúng người. Khi đủ điều kiện, runtime giao lại việc qua inbox và lưu kết quả trên thẻ. Nếu có hạn, runtime báo quản lý một lần khi quá hạn. Chủ có thể xem ở Board. Việc đổi người phụ trách hủy lượt chờ cũ. Tin nhắn riêng vẫn hoạt động độc lập. Bot phải gửi yêu cầu cho đồng nghiệp và chọn tín hiệu phù hợp với quyền thực tế của họ.

**Ví dụ.** Designer cần Marketing kiểm tra nội dung bản nháp. Designer lưu Markdown trong Space, yêu cầu Marketing review đúng phiên bản gắn với thẻ, rồi nhắn riêng đường dẫn và mã review. Designer có thể chờ quyết định trên thẻ của mình. Khi Marketing yêu cầu sửa, Designer được gọi lại để đọc nhận xét và chỉnh tài liệu. Nếu bản thảo đã đổi, quyết định cũ chỉ còn là bằng chứng cho bản đã xem.

## Ví dụ xuyên suốt — phát hiện nguy cơ trễ giao hàng

Giả sử chủ đã kết nối sự kiện thay đổi tồn kho. Bot Vận hành quản lý bot Kho. Bot Chăm sóc khách hàng thuộc nhánh Kinh doanh. Chủ giữ quyền duyệt thay đổi ngày đã hứa với khách. Đây là kịch bản thiết kế để kiểm thử.

1. **Kho phát hiện vấn đề.** Sự kiện đánh thức Kho. Kho xác nhận thiếu 20 sản phẩm, tìm thẻ liên quan và gửi Vận hành đường dẫn số liệu. Nếu chỉ là sai số đã được điều chỉnh, Kho ghi kết quả và dừng tại đây.
2. **Vận hành phân việc.** Vận hành giao Kho kiểm tra kho dự phòng. Đồng thời dùng `request_work` để đề nghị quản lý Kinh doanh bố trí người xác định các đơn chịu ảnh hưởng. Hai nhánh có thể làm song song.
3. **Đồng nghiệp tự trao đổi.** Ngay trong nhóm giao hàng, Kho hỏi “@kinh-doanh Có thể giao từng phần cho những đơn nào?”. Bên Kinh doanh trả lời bằng số lượng đã tổng hợp. Danh sách khách nằm trong tài liệu giới hạn người đọc. Chủ chưa cần tham gia.
4. **Vận hành xử lý ngoại lệ.** Nếu đủ hàng và giữ được lịch, Vận hành cập nhật kế hoạch trong phạm vi được giao. Nếu phải đổi lịch, bot lưu hai phương án vào Space và gửi chủ một câu hỏi cụ thể kèm tác động của từng phương án. Chỉ phần cam kết với khách phải chờ duyệt.
5. **Khép việc.** Sau quyết định của chủ, Vận hành chuyển phương án đã duyệt cho đúng người, kiểm tra kết quả và báo lại số đơn đã xử lý, số đơn còn vướng và liên kết tài liệu. Nếu sự kiện cũ được gửi lại, đội phải nhận ra việc đã xử lý.

## Tiêu chí nghiệm thu hành vi

- Hỏi một số liệu đơn giản không phát sinh nhóm, cuộc họp hay thẻ dư thừa.
- Hai bot khác nhánh hỏi đáp trực tiếp được. Khi cần thay đổi ưu tiên công việc của nhánh kia, yêu cầu đến đúng quản lý.
- Bot tạo nhóm cùng chủ và hai đồng nghiệp, gửi câu hỏi chung. Hai đồng nghiệp có thể trao đổi ngay cả khi chủ chưa gửi tin và chưa có thẻ Kanban.
- Chủ mở nhóm thấy toàn bộ trao đổi trong một lịch sử, có thể trả lời một tin cũ ngay tại đó. Chat riêng không xuất hiện trong nhóm.
- Khi không còn thông tin mới, bot ngừng trả lời. Một thành viên có thể đặt câu hỏi mới ngay trong nhóm cũ.
- Nếu người nhận bị tạm dừng, người giao không báo rằng công việc đang chạy. Nếu chủ hủy, bot không tự giao lại.
- Từ báo cáo cuối, chủ lần được người giao, người thực hiện, người kiểm tra nếu có, bằng chứng và quyết định còn chờ.

## Quản lý trong bản hiện tại

- Cơ cấu quản lý được lưu ở server. Chủ có thể nhắn riêng cho Main để đổi tuyến báo cáo. Quyền tạm thời trên từng Board do chủ cấp hoặc thu hồi qua API có chữ ký.
- **Board** chỉ đánh dấu thẻ đang chờ hoặc quá hạn. Mở thẻ để xem lý do, người cần phản hồi và kết quả.
- **Space** lưu phiên bản Markdown được gửi review và người ra quyết định. Bot kiểm tra lại phiên bản trước khi sử dụng kết quả.

## Phần còn mở

Ưu tiên kiểm tra cách bot tự chọn người phối hợp và chi phí của nhóm đông trong nhiều tình huống. Hiện mỗi thẻ chờ một điều kiện. Chưa tự suy ra quan hệ phụ thuộc từ mọi tin nhắn. Quyền tạm thời giới hạn ở Board. Việc mở rộng sang dữ liệu, dịch vụ hoặc cho phép bot ủy quyền tiếp cần xác định rõ phạm vi. Báo cáo hiện là số liệu và trạng thái trực tiếp trên Board. Nhận xét về hiệu quả và bài học dài hạn vẫn cần kiểm chứng trước khi lưu.
