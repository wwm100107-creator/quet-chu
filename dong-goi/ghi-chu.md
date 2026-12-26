Biến ảnh chụp trang sách thành Word, PDF hoặc văn bản, chạy ngay trên máy.

**Mới trong 1.2.1:** máy có card đồ họa đủ mạnh thì app ẩn ô **Đọc bằng CPU (chậm)**, vì nó đọc không đúng hơn mà chậm
hơn nhiều. Ô này vẫn có trên máy không có card đủ mạnh, và tự hiện khi card đang bận tới mức không chạy nổi mô hình.

**Mới trong 1.2.0**

- **Gom ảnh đúng hơn hẳn với ảnh chụp màn hình phóng to dần.** Bản cũ hay gộp nhiều trang làm một, nên mất trang, lẫn chữ,
  sai số trong bảng. Thử trên 1.652 ảnh của 71 trang: đúng cả 71 trang. App còn dựng lại tấm ảnh gốc từ các mảnh và tự
  bỏ nút, thanh vuốt của điện thoại.
- **Word có bảng thật**, kể cả ô gộp, **hình minh hoạ** cắt từ trang, **công thức sửa được** và tiêu đề Heading 1 tới 4.
- **Ít sai chính tả hơn:** app đối chiếu cả tài liệu để sửa các cặp hay nhầm như "diện hoạt / điện hoạt",
  "cân / cần". Số chỗ tô vàng cũng ít đi nhiều.
- Mô hình viết lặp thì app ngắt ngay và cho đọc lại.
- Số trang in được lấy ra khỏi phần chữ, và dùng để báo khi có vẻ thiếu trang hay sai thứ tự.
- Máy bận thì app chờ mô hình nạp tới 10 phút, không bỏ cuộc sau 3 phút như trước.

Còn thiếu: chữ nghiêng, và chữ đậm nằm giữa câu, chưa được giữ.

| Máy | File |
|---|---|
| Windows 10, 11 | `…-windows-x64.zip`: giải nén, bấm đúp `quetchu.exe` |
| Linux x64 | `…-linux-x64.AppImage`: cho phép chạy rồi bấm đúp (hoặc bản `.tar.gz`) |
| macOS 13.3+, chip Apple | `…-macos-arm64.dmg`: kéo vào Applications |

- Lần mở đầu tiên app hỏi tải hai mô hình đọc chữ (7,7 GB). Sau đó app không cần mạng.
- Cần card đồ họa còn trống khoảng 6,3 GB, hoặc Mac chip Apple từ 16 GB RAM. Không có thì bật
  **Đọc bằng CPU (chậm)**: đọc tốt như vậy nhưng mỗi trang mất vài phút (máy yếu có khi hơn 10 phút), cần
  khoảng 8 GB RAM còn trống.
- Nâng từ bản cũ mà không tải lại mô hình: trên Windows, chép hai thư mục `chandra` và `soi-chu` trong `engine` của bản cũ
  sang `engine` của bản mới. Linux và macOS tự dùng lại mô hình cũ.
- App chưa có chứng thư ký số nên Windows và macOS sẽ cảnh báo ở lần mở đầu. Cách mở có trong
  [README](https://github.com/wwm100107-creator/quet-chu#tải-và-mở).
- Bản Windows đã thử kỹ với ảnh thật và card đồ họa. Bản Linux và macOS mới được thử tự động, chưa thử trên card đồ họa thật.
