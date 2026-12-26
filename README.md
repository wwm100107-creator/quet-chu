<p align="center"><img src="assets/logo.png" width="120" alt="Logo Quét Chữ"></p>
<h1 align="center">Quét Chữ</h1>
<p align="center">Biến ảnh chụp trang sách thành Word, PDF hoặc văn bản. Chạy ngay trên máy bạn, ảnh không gửi đi đâu.</p>
<p align="center"><a href="https://github.com/wwm100107-creator/quet-chu/releases/latest"><b>Tải về</b></a> · Windows · Linux · macOS</p>

<p align="center"><img src="assets/man-hinh.png" alt="App đang mở một trang đã đọc xong: cột trái là ảnh, giữa là trang nắn phẳng, phải là chữ" width="860"></p>

*In English: Quét Chữ turns phone photos of (mostly Vietnamese) book pages into editable text. It works out which
close-up belongs to which page, stitches them together, and reads them with local vision models. The interface is in
Vietnamese.*

## App làm được gì

- Nhận cả đống ảnh một lượt, tự biết **hình sup** (ảnh chụp gần) nào của trang nào rồi ghép vào chỗ mờ.
- Nhận cả **ảnh chụp màn hình phóng to dần**: chụp màn hình lúc xem trọn trang, rồi phóng to chụp từng mảnh. App dựng lại
  tấm ảnh gốc ở độ nét cao nhất và tự bỏ nút, thanh vuốt của điện thoại.
- Nắn thẳng trang cong, bỏ bóng, san sáng.
- Đọc bằng ba bộ đọc bỏ phiếu cho từng từ. Từ nào chưa chắc thì **tô vàng** để bạn dò lại.
- Xuất Word, PDF, TXT, hoặc Word để mở bằng Google Tài liệu. Giữ tiêu đề (Heading 1 tới 4), căn lề, chữ đậm, mục lục,
  **bảng thật** có ô gộp, **hình minh hoạ** cắt từ trang, và công thức (trong Word là công thức sửa được).
- Lấy số trang in trên giấy ra khỏi phần chữ, và dùng nó để báo khi có vẻ thiếu trang hay sai thứ tự.

## Tải và mở

Vào [trang phát hành](https://github.com/wwm100107-creator/quet-chu/releases/latest) và chọn file cho máy của bạn.

| Máy | File | Cách mở |
|---|---|---|
| Windows 10, 11 | `…-windows-x64.zip` | Giải nén, bấm đúp `quetchu.exe`. Nếu Windows hiện "đã bảo vệ PC của bạn": **Thông tin thêm** → **Vẫn chạy**. |
| Linux x64 | `…-linux-x64.AppImage` | Chuột phải → Thuộc tính → cho phép chạy, rồi bấm đúp. Cần Ubuntu 22.04, Debian 12, Fedora 36 trở lên. |
| macOS 13.3+, chip Apple | `…-macos-arm64.dmg` | Kéo QuetChu vào Applications rồi mở. Lần đầu macOS sẽ chặn: vào **Cài đặt hệ thống → Quyền riêng tư và bảo mật → Vẫn mở**. |

Windows và macOS cảnh báo vì app chưa mua chứng thư ký số. Trên Mac, nếu vẫn không mở được thì chạy lệnh này trong
Terminal: `xattr -dr com.apple.quarantine /Applications/QuetChu.app`

**Lần mở đầu tiên** app hỏi tải hai mô hình đọc chữ, tổng cộng 7,7 GB. Tải một lần, đứt giữa chừng thì tải tiếp được.
Đó là lúc duy nhất app cần mạng.

## Cần máy thế nào

- **Card đồ họa còn trống khoảng 6,3 GB bộ nhớ** (NVIDIA hoặc AMD có driver Vulkan), hoặc Mac chip Apple từ 16 GB RAM.
- Không có card như vậy thì bật **Đọc bằng CPU (chậm)** cạnh nút Đọc chữ: vẫn hai mô hình đó, nhưng mỗi trang mất vài
  phút (máy yếu có khi hơn 10 phút) và cần khoảng 8 GB RAM còn trống. Máy có card đủ mạnh thì app ẩn ô này, chỉ hiện ra
  khi card đang bận tới mức không chạy nổi mô hình.
- Không bật thì app chỉ còn bộ đọc phụ, sai nhiều hơn hẳn và có báo ở từng trang.
- Ổ đĩa trống khoảng 8 GB.
- Với card NVIDIA RTX 2000 Ada, mỗi trang mất khoảng 35 giây.

### Đã thử tới đâu

- **Windows**: thử kỹ với ảnh thật, có card đồ họa.
- **Linux**: thử tự động trọn vẹn, từ tải mô hình tới đọc xong trang mẫu, nhưng bằng CPU. Chưa thử trên card đồ họa thật.
- **macOS**: thử tự động trên máy Mac ảo: mở app, bộ đọc phụ, mô hình soi chữ. Chưa thử mô hình đọc cả trang vì máy ảo
  thiếu RAM.
- Bạn gặp lỗi thì [báo giúp](https://github.com/wwm100107-creator/quet-chu/issues).
- Mac chip Intel chưa được hỗ trợ.

## Dùng

1. Kéo cả đống ảnh (hoặc cả thư mục) vào cửa sổ. Không cần đổi tên hay sắp xếp.
2. Xem cột trái: mỗi trang có một ảnh lớn và các hình sup của nó. Viền cam là hình app chỉ đoán.
   Bấm chuột phải vào ảnh để chuyển sang trang khác, tách trang, đổi thứ tự hoặc bỏ.
3. Bấm **Đọc chữ**.
4. Sửa ở cột phải. Từ tô vàng là từ nên xem lại; từ gạch chân là chỗ các bộ đọc hơi khác nhau hoặc app đã sửa.
   Chọn đoạn nào thì ảnh ở giữa tô sáng đúng đoạn đó.
5. **Xuất file**.

### Chụp sao cho dễ đọc

- Mỗi trang một ảnh toàn cảnh, thấy đủ bốn mép giấy.
- Hình sup chụp gần chỗ khó đọc, chừa thêm vài dòng xung quanh để app biết nó nằm đâu.
- Dùng ảnh gốc. Ảnh gửi qua Zalo, Messenger thường bị nén nhỏ lại.

### Hai điều nên nhớ

- Mô hình ngôn ngữ có thể viết ra một từ nghe hợp lý mà trên giấy không có. Hai bộ đọc còn lại soi chéo để sửa hoặc
  tô vàng những chỗ này, nhưng không bảo đảm bắt được hết. Số liệu, tên riêng, liều lượng thì nên tự dò lại.
- Chữ nghiêng, và chữ đậm nằm giữa câu, chưa được giữ. Trong file TXT thì bảng thành từng dòng, các ô cách nhau bằng
  dấu `|`.

## Dòng lệnh

```
quetchu-cli <ảnh hoặc thư mục> --xuat ket-qua.docx --xuat ket-qua.pdf
quetchu-cli <ảnh hoặc thư mục> --cpu --xuat ket-qua.docx
quetchu-cli --tai-mo-hinh
quetchu-cli --help
```

Trong AppImage: `./quet-chu-….AppImage --cli …`. Trên Mac: `/Applications/QuetChu.app/Contents/MacOS/quetchu-cli`.

Máy có nhiều card thì chọn bằng biến `QUETCHU_CARD` (tên lấy từ `llama-server --list-devices`). `--cpu` là nút
**Đọc bằng CPU (chậm)** trong app: trang mẫu đọc đúng như dùng card. Mỗi trang mất 3 tới 4 phút trên Core i7-13850HX,
4 tới 11 phút trên máy 4 nhân, 16 GB RAM.

## Mô hình nằm ở đâu, gỡ app thế nào

| Máy | Chỗ để mô hình |
|---|---|
| Windows | thư mục `engine` cạnh `quetchu.exe` (hoặc `%LOCALAPPDATA%\QuetChu` nếu chỗ đó không ghi được) |
| Linux | `~/.local/share/quetchu` |
| macOS | `~/Library/Application Support/QuetChu` |

Gỡ app: xoá app và thư mục đó.

## Cách hoạt động

1. `features.rs`, `grouping.rs`: tìm điểm đặc trưng (SIFT), so từng cặp ảnh, chỉ nhận khi các điểm cùng theo một
   phép biến đổi hình học **và** chữ ở vùng chung trùng nhau thật. Ảnh ít phóng to nhất trong nhóm là trang chính.
   `series.rs`: loạt ảnh chụp màn hình thì mảnh và toàn cảnh là cùng một ảnh, chỉ khác độ phóng và chỗ đứng. Ràng buộc
   này đủ chặt để đặt từng mảnh chính xác dưới một điểm ảnh, nên dựng lại được tấm ảnh gốc mà không cần căn chỉnh.
2. `mosaic.rs`: chồng hình sup lên trang chính, mỗi điểm lấy từ ảnh rõ nhất. Căn xong thì soát lại từng vùng; vùng nào
   lệch thì tính lại phép đặt hình, vẫn không khớp thì dùng ảnh trang chính ở đó.
3. `rectify.rs`, `clean.rs`: đo độ nghiêng của dòng chữ ở từng vùng rồi nắn thẳng, san sáng, bỏ bóng gáy sách.
4. `chandra.rs`, `markup.rs`: mô hình Chandra OCR 2 đọc cả trang trên card đồ họa hoặc CPU, cho ra câu chữ và bố cục.
   App theo dõi từng chữ nó viết: thấy viết lặp thì ngắt ngay rồi cho đọc lại. `formula.rs` đổi công thức LaTeX thành chữ
   dễ đọc và thành công thức của Word.
5. `ocr.rs`, `vote.rs`, `vn.rs`: bộ đọc phụ (Tesseract) đọc cùng trang đó, cho biết từng từ nằm đâu.
   Rồi mô hình soi chữ (PaddleOCR-VL bản dạy riêng tiếng Việt) đọc lại từng dòng cắt rời. Nó không thấy câu trên câu
   dưới nên ít đoán theo ngữ cảnh hơn.
6. `fuse.rs`: bỏ phiếu ba bên. Hai bên soi cùng thấy một từ khác với Chandra thì theo hai bên đó (trừ dấu trên chữ in
   hoa, chỗ cả hai cùng yếu). Các chỗ bất đồng còn lại thì giữ chữ của Chandra và tô vàng.
7. `marks.rs`, `glyphs.rs`: đo nét trên ảnh để phân biệt `d` với `đ`; các dấu khác mà đo thấy lạ thì tô vàng.
8. `contents.rs`: sửa số mục lục theo thứ tự, dùng khi chỉ có bộ đọc phụ.
9. `layout.rs`, `export.rs`: đoạn văn, mục lục có chấm dẫn, xuất file.
10. `store.rs`: tải mô hình theo từng khúc, tải tiếp khi đứt mạng, soát mã băm.

## Dựng từ mã nguồn

Cần [Rust](https://rustup.rs), cùng Git Bash và 7-Zip (Windows) hoặc cmake và trình dịch C++ (Linux, macOS).

```
bash dong-goi/engine.sh        # lấy Tesseract, llama.cpp vào thư mục engine
cargo run --release            # mở app
cargo test --release           # kiểm thử
bash dong-goi/goi.sh           # đóng gói vào dist/
```

Đẩy nhãn `v…` lên GitHub thì [quy trình đóng gói](.github/workflows/dong-goi.yml) tự dựng cả ba bản và phát hành.

Vài phép thử cần thêm thứ khác nên mặc định bỏ qua: `QUETCHU_TEST_IMAGES=<thư mục ảnh>` để thử trên ảnh thật,
`QUETCHU_TEST_SAMPLE=1` (hoặc `cpu`) để đọc trang mẫu bằng mô hình thật.

## Giấy phép

Mã nguồn của app: [MIT](LICENSE). Các phần khác giữ giấy phép riêng:

- **Chandra OCR 2** (Datalab, [OpenRAIL-M sửa đổi](https://huggingface.co/datalab-to/chandra-ocr-2)): dùng cho cá nhân và
  nghiên cứu được. Công ty có doanh thu hoặc vốn gọi trên 2 triệu USD, hoặc sản phẩm cạnh tranh với Datalab, thì phải
  xin giấy phép riêng. App không kèm mô hình này, chỉ tải khi bạn đồng ý.
- **PaddleOCR-VL-1.6** bản tiếng Việt v5 của [hataphu](https://huggingface.co/hataphu/PaddleOCR-VL-1.6-vi-gguf): Apache 2.0, cũng tải riêng.
- **llama.cpp** (MIT), **Tesseract** 5.5.6 (Apache 2.0), phông Liberation và Be Vietnam Pro (OFL 1.1): kèm trong gói.
  Giấy phép của các thư viện khác nằm trong thư mục `giay-phep` của gói.
