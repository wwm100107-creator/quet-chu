#!/usr/bin/env bash
# Lấy và dựng các chương trình đọc chữ mà app gọi, đặt vào thư mục engine. Mọi phiên bản đều ghim cứng và soát mã băm.
#   bash dong-goi/engine.sh [thư mục đích, mặc định: engine]
# Cần: curl, tar, unzip hoặc 7z. Linux và macOS cần thêm cmake, git và trình dịch C++ (để dựng Tesseract).
# Hai mô hình lớn không nằm ở đây: app tự tải khi người dùng đồng ý, hoặc chạy `quetchu-cli --tai-mo-hinh`.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p "${1:-engine}"
OUT=$(cd "${1:-engine}" && pwd)
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

LLAMA=b13689
LLAMA_WIN=3511cbf8e60bcaa85bc11d5ad52ac5f1524992f76ff96f260975c1d8215c00f5
LLAMA_LINUX=83cf4b986f4c8d05b0318ed838b5175612177a0aebcaa277c7bf457f46ae5b8c
LLAMA_MAC=f32c2a356a543af62a5b0ac607fed704271279d1dba05ce4650268f40adb0a19
TESS_WIN_URL=https://github.com/tesseract-ocr/tesseract/releases/download/5.5.6/tesseract-ocr-w64-setup-5.5.6.20261219.exe
TESS_WIN=094084a2c183be3b2d834ae5e15a942ebb85695ea164b1364e50d650c931d7e8
BEST=e12c65a915945e4c28e237a9b52bc4a8f39a0cec
FULL=ced78752cc61322fb554c280d13360b35b8684e4

# lay <địa chỉ> <sha256> <file>
lay() {
  mkdir -p "$(dirname "$3")"
  curl -fsSL --retry 5 --retry-all-errors -o "$3" "$1"
  local sum
  sum=$( (sha256sum "$3" 2>/dev/null || shasum -a 256 "$3") | cut -d' ' -f1 | tr -d '\\')
  [ "$sum" = "$2" ] || { echo "Sai mã băm: $1 ($sum)" >&2; exit 1; }
  echo "xong $(basename "$3")"
}

data=https://raw.githubusercontent.com/tesseract-ocr
lay $data/tessdata_best/$BEST/vie.traineddata b6b49293d95d0b6dbd8780174627e82c75be957b6f4ed9862155540d6b00bb45 "$OUT/no-ron/vie.traineddata"
lay $data/tessdata_best/$BEST/eng.traineddata 8280aed0782fe27257a68ea10fe7ef324ca0f8d85bd2fd145d1c2b560bcb66ba "$OUT/no-ron/eng.traineddata"
lay $data/tessdata/$FULL/vie.traineddata 164d9bed7e5a6444586d39434cc1adf4df976cfe23cffd6468e444c94703640a "$OUT/co-dien/vie.traineddata"
lay $data/tessdata/$FULL/eng.traineddata daa0c97d651c19fba3b25e81317cd697e9908c8208090c94c3905381c23fc047 "$OUT/co-dien/eng.traineddata"

mkdir -p "$OUT/llama" "$OUT/tesseract"
llama=https://github.com/ggml-org/llama.cpp/releases/download/$LLAMA/llama-$LLAMA-bin

# Tesseract gói gọn trong một file, chỉ cần đọc PNG nên bỏ hết thư viện ảnh khác.
dung_tesseract() {
  local pre=$TMP/pre jobs
  jobs=$(getconf _NPROCESSORS_ONLN)
  local chung=(-DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$pre" -DCMAKE_PREFIX_PATH="$pre" -DCMAKE_INSTALL_LIBDIR=lib -DBUILD_SHARED_LIBS=OFF -DCMAKE_POSITION_INDEPENDENT_CODE=ON)
  # nguon <kho> <nhãn> <commit>
  nguon() {
    git clone -q --depth 1 -b "$2" "https://github.com/$1" "$TMP/${1#*/}"
    [ "$(git -C "$TMP/${1#*/}" rev-parse HEAD)" = "$3" ] || { echo "Nhãn $1 $2 đã bị đổi" >&2; exit 1; }
  }
  nguon pnggroup/libpng v1.6.59 cd952f49f95bb27154ae77dbb103032d95f6e580
  nguon DanBloomberg/leptonica 1.87.0 13275a278eb55b5746e33f95fbf5a2c8f604b3ab
  nguon tesseract-ocr/tesseract 5.5.6 fd17c671c51d6f752f5497345b8cd789297042a6
  cmake -S "$TMP/libpng" -B "$TMP/b1" "${chung[@]}" -DPNG_SHARED=OFF -DPNG_STATIC=ON -DPNG_FRAMEWORK=OFF -DPNG_TESTS=OFF -DPNG_TOOLS=OFF
  cmake --build "$TMP/b1" -j "$jobs" --target install
  cmake -S "$TMP/leptonica" -B "$TMP/b2" "${chung[@]}" -DSW_BUILD=OFF -DENABLE_GIF=OFF -DENABLE_JPEG=OFF -DENABLE_TIFF=OFF -DENABLE_WEBP=OFF -DENABLE_OPENJPEG=OFF -DPNG_LIBRARY="$pre/lib/libpng.a" -DPNG_PNG_INCLUDE_DIR="$pre/include"
  cmake --build "$TMP/b2" -j "$jobs" --target install
  cmake -S "$TMP/tesseract" -B "$TMP/b3" "${chung[@]}" -DSW_BUILD=OFF -DBUILD_TRAINING_TOOLS=OFF -DGRAPHICS_DISABLED=ON -DDISABLE_CURL=ON -DDISABLE_ARCHIVE=ON -DDISABLE_TIFF=ON -DOPENMP_BUILD=OFF -DINSTALL_CONFIGS=OFF
  cmake --build "$TMP/b3" -j "$jobs" --target tesseract
  install -m 755 "$TMP/b3/bin/tesseract" "$OUT/tesseract/tesseract"
  strip "$OUT/tesseract/tesseract"
  cp "$TMP/tesseract/LICENSE" "$OUT/tesseract/LICENSE-tesseract.txt"
  cp "$TMP/leptonica/leptonica-license.txt" "$OUT/tesseract/LICENSE-leptonica.txt"
  cp "$TMP/libpng/LICENSE" "$OUT/tesseract/LICENSE-libpng.txt" 2>/dev/null || cp "$TMP/libpng/LICENSE.md" "$OUT/tesseract/LICENSE-libpng.txt"
}

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)
    lay $llama-ubuntu-vulkan-x64.tar.gz $LLAMA_LINUX "$TMP/l.tgz"
    tar xzf "$TMP/l.tgz" -C "$TMP"
    (cd "$TMP/llama-$LLAMA" && cp -P llama-server LICENSE libllama-server-impl.so libllama-common.so* libllama.so* libmtmd.so* libggml*.so* "$OUT/llama/")
    # Nhiều máy Linux không cài sẵn thư viện này.
    cp -L "$(gcc -print-file-name=libgomp.so.1)" "$OUT/llama/libgomp.so.1"
    dung_tesseract ;;
  Darwin-arm64)
    lay $llama-macos-arm64.tar.gz $LLAMA_MAC "$TMP/l.tgz"
    tar xzf "$TMP/l.tgz" -C "$TMP"
    (cd "$TMP/llama-$LLAMA" && cp -P llama-server LICENSE libllama-server-impl.dylib libllama-common*.dylib libllama.*dylib libmtmd*.dylib libggml*.dylib "$OUT/llama/")
    dung_tesseract ;;
  MINGW*-x86_64 | MSYS*-x86_64)
    lay $llama-win-vulkan-x64.zip $LLAMA_WIN "$TMP/l.zip"
    mkdir "$TMP/l" && 7z x -y -bso0 -o"$TMP/l" "$TMP/l.zip"
    (cd "$TMP/l" && cp llama-server.exe llama-server-impl.dll llama-common.dll llama.dll mtmd.dll ggml*.dll libomp.dll LICENSE* "$OUT/llama/")
    lay $TESS_WIN_URL $TESS_WIN "$TMP/t.exe"
    mkdir "$TMP/t" && 7z x -y -bso0 -o"$TMP/t" "$TMP/t.exe"
    # Chỉ lấy các thư viện mà tesseract.exe thật sự gọi tới.
    cp "$TMP/t/tesseract.exe" "$OUT/tesseract/"
    cp dong-goi/tesseract.exe.manifest "$OUT/tesseract/"
    (cd "$TMP/t" && ldd tesseract.exe | awk '{print $1}' | while read -r f; do if [ -f "$f" ]; then cp "$f" "$OUT/tesseract/"; fi; done)
    mkdir -p "$OUT/tesseract/doc" && cp "$TMP"/t/doc/{AUTHORS,LICENSE,sbom.spdx.json} "$OUT/tesseract/doc/" ;;
  *) echo "Chưa hỗ trợ $(uname -sm). App chạy trên Windows x64, Linux x64 và macOS chip Apple." >&2; exit 1 ;;
esac
echo "engine đã sẵn sàng ở $OUT"
