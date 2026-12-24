#!/usr/bin/env bash
# Mở app thật với trang mẫu, đợi vài giây, chụp màn hình rồi tắt. Máy không có màn hình (Linux) thì dùng màn hình ảo.
set -euo pipefail
cd "$(dirname "$0")/.."
export QUETCHU_DATA=${QUETCHU_DATA:-$PWD/dist/tam/du-lieu}
mkdir -p dist/anh
case "$(uname -s)" in
  Linux)
    sudo apt-get install -y -qq xvfb x11-apps imagemagick mesa-vulkan-drivers libegl1 libgl1-mesa-dri libxkbcommon-x11-0 > /dev/null
    app=(dist/quet-chu-*.AppImage)
    Xvfb :77 -screen 0 1440x900x24 & export DISPLAY=:77; sleep 2
    "${app[0]}" --appimage-extract-and-run tests/mau & pid=$!
    sleep 15; import -window root dist/anh/linux.png ;;
  Darwin)
    dist/tam/dmg/QuetChu.app/Contents/MacOS/quetchu tests/mau & pid=$!
    sleep 15; screencapture -x dist/anh/macos.png || true ;;
  *)
    "dist/tam/Quet Chu/quetchu.exe" tests/mau & pid=$!
    sleep 15
    powershell -NoProfile -Command 'Add-Type -AssemblyName System.Windows.Forms,System.Drawing; $b=[Windows.Forms.Screen]::PrimaryScreen.Bounds; $i=New-Object Drawing.Bitmap $b.Width,$b.Height; [Drawing.Graphics]::FromImage($i).CopyFromScreen(0,0,0,0,$i.Size); $i.Save("dist/anh/windows.png")' || true ;;
esac
kill -0 $pid || { echo "App tự tắt sau khi mở" >&2; exit 1; }
kill $pid || true
echo "App mở được và còn chạy sau 15 giây"
