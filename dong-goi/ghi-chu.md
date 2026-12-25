Biến ảnh chụp trang sách thành Word, PDF hoặc văn bản, chạy ngay trên máy.

**Mới trong 1.1.0:** ô **Đọc bằng CPU (chậm)** cạnh nút Đọc chữ (dòng lệnh: `--cpu`). Máy không có card đồ họa đủ mạnh
giờ cũng dùng được hai mô hình đọc chữ thay vì chỉ bộ đọc phụ. Đang dùng bản 1.0.0 thì không phải tải lại mô hình,
xem cách giữ ở cuối trang.

| Máy | File |
|---|---|
| Windows 10, 11 | `…-windows-x64.zip`: giải nén, bấm đúp `quetchu.exe` |
| Linux x64 | `…-linux-x64.AppImage`: cho phép chạy rồi bấm đúp (hoặc bản `.tar.gz`) |
| macOS 13.3+, chip Apple | `…-macos-arm64.dmg`: kéo vào Applications |

- Lần mở đầu tiên app hỏi tải hai mô hình đọc chữ (7,7 GB). Sau đó app không cần mạng.
- Cần card đồ họa còn trống khoảng 6,3 GB, hoặc Mac chip Apple từ 16 GB RAM. Không có thì bật
  **Đọc bằng CPU (chậm)**: đọc tốt như vậy nhưng mỗi trang mất vài phút (máy yếu có khi hơn 10 phút), cần
  khoảng 8 GB RAM còn trống.
- Nâng từ 1.0.0 mà không tải lại mô hình: trên Windows, chép hai thư mục `chandra` và `soi-chu` trong `engine` của bản cũ
  sang `engine` của bản mới. Linux và macOS tự dùng lại mô hình cũ.
- App chưa có chứng thư ký số nên Windows và macOS sẽ cảnh báo ở lần mở đầu. Cách mở có trong
  [README](https://github.com/wwm100107-creator/quet-chu#tải-và-mở).
- Bản Windows đã thử kỹ với ảnh thật và card đồ họa. Bản Linux và macOS mới được thử tự động, chưa thử trên card đồ họa thật.
