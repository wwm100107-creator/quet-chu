#!/usr/bin/env bash
# Chạy thử đúng gói vừa đóng, trên trang mẫu: bash dong-goi/thu.sh
# Mặc định máy thử không có mô hình lớn nên app dùng bộ đọc phụ; THU_MO_HINH=1 thì đòi kết quả của mô hình.
# THU_THEM: tham số thêm cho dòng lệnh, ví dụ --cpu.
set -euo pipefail
cd "$(dirname "$0")/.."
export QUETCHU_DATA=${QUETCHU_DATA:-$PWD/dist/tam/du-lieu}
case "$(uname -s)" in
  Linux) goc=$(echo dist/quet-chu-*.AppImage) ;;
  Darwin) goc=dist/tam/dmg/QuetChu.app ;;
  *) goc="dist/tam/Quet Chu" ;;
esac
# Đặt gói vào thư mục có dấu cách và dấu tiếng Việt, như người dùng thật hay làm.
nha="dist/tam/Quét Chữ (bản mới)"; rm -rf "$nha"; mkdir -p "$nha"; cp -R "$goc" "$nha/"
case "$(uname -s)" in
  Linux) cli=("$nha/$(basename "$goc")" --appimage-extract-and-run --cli); chmod +x "${cli[0]}" ;;
  Darwin) cli=("$nha/QuetChu.app/Contents/MacOS/quetchu-cli") ;;
  *) cli=("$nha/Quet Chu/quetchu-cli.exe") ;;
esac
ra=dist/tam/ket-qua; rm -rf $ra; mkdir -p $ra
"${cli[@]}" tests/mau ${THU_THEM:-} --xuat $ra/a.txt --xuat $ra/a.docx --xuat $ra/a.pdf | tee $ra/nhat-ky.txt
echo "----------------"; cat $ra/a.txt; echo "----------------"
grep -q "2 ảnh (0 bỏ qua) -> 1 trang" $ra/nhat-ky.txt
[ "$(head -c 4 $ra/a.pdf)" = "%PDF" ] && [ "$(head -c 2 $ra/a.docx)" = "PK" ]
if [ "${THU_MO_HINH:-0}" = 1 ]; then
  ! grep -q "Lưu ý" $ra/nhat-ky.txt || { echo "Mô hình không chạy trọn vẹn" >&2; exit 1; }
else
  grep -q "Không dùng được mô hình mạnh" $ra/nhat-ky.txt
  ! grep -q "bị lỗi" $ra/nhat-ky.txt || { echo "Bộ đọc phụ không chạy trọn vẹn" >&2; exit 1; }
fi
# Đếm số từ đúng thứ tự so với chữ thật trên trang mẫu.
tr -s ' \t\r\n' '\n' < tests/mau/dung.txt > $ra/dung; tr -s ' \t\r\n' '\n' < $ra/a.txt > $ra/doc
sai=$(diff $ra/dung $ra/doc | grep -c '^<' || true); tong=$(grep -c . $ra/dung)
echo "Sai $sai / $tong từ"
[ "$sai" -le "${SAI_NHIEU_NHAT:-12}" ]
