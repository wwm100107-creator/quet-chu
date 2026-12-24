#!/usr/bin/env bash
# Gói app thành file tải về, đặt trong dist/. Chạy sau `cargo build --release --locked` và `dong-goi/engine.sh`.
set -euo pipefail
cd "$(dirname "$0")/.."
VER=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
rm -rf dist/tam && mkdir -p dist/tam
bo_engine=(tesseract llama no-ron co-dien)

# Giấy phép của app, phông chữ và mọi thư viện Rust nằm trong file chạy.
giay_phep() {
  mkdir -p "$1"
  cp LICENSE "$1/quet-chu.txt"
  cp assets/fonts/*-OFL.txt dong-goi/giay-phep/*.txt "$1/"
  cargo metadata --locked --format-version 1 --filter-platform "$2" |
    jq -r '.packages[] | select(.source != null) | [.name, .version, (.license // "?"), (.manifest_path | sub("[/\\\\]Cargo.toml$"; ""))] | @tsv' | tr -d '\r' | sort |
    while IFS=$'\t' read -r ten ban phep noi; do
      printf '\n======== %s %s (%s)\n' "$ten" "$ban" "$phep"
      find "${noi//\\//}" -maxdepth 1 -type f \( -iname 'license*' -o -iname 'copying*' -o -iname 'notice*' \) | sort | while read -r f; do cat "$f"; echo; done
    done > "$1/thu-vien-rust.txt"
}

case "$(uname -s)" in
  Linux)
    D=dist/tam/quet-chu; mkdir -p "$D/engine"
    install -m 755 target/release/quetchu target/release/quetchu-cli "$D/"
    strip "$D/quetchu" "$D/quetchu-cli"
    for e in "${bo_engine[@]}"; do cp -a "engine/$e" "$D/engine/"; done
    cp README.md "$D/"; cp assets/logo.png "$D/quetchu.png"; cp dong-goi/quetchu.desktop "$D/"
    giay_phep "$D/giay-phep" x86_64-unknown-linux-gnu
    tar czf "dist/quet-chu-$VER-linux-x64.tar.gz" -C dist/tam quet-chu
    # AppImage: một file duy nhất, bấm đúp là chạy.
    A=dist/tam/AppDir; mkdir -p "$A/usr/lib" "$A/usr/share/icons/hicolor/256x256/apps" "$A/usr/share/applications"
    cp -a "$D" "$A/usr/lib/quetchu"
    cp assets/logo.png "$A/quetchu.png"; cp assets/logo.png "$A/usr/share/icons/hicolor/256x256/apps/quetchu.png"; ln -s quetchu.png "$A/.DirIcon"
    cp dong-goi/quetchu.desktop "$A/"; cp dong-goi/quetchu.desktop "$A/usr/share/applications/"
    cat > "$A/AppRun" <<'R'
#!/bin/sh
d=$(dirname "$(readlink -f "$0")")/usr/lib/quetchu
# `./QuetChu.AppImage --cli ...` chạy bản dòng lệnh.
if [ "$1" = "--cli" ]; then shift; exec "$d/quetchu-cli" "$@"; fi
exec "$d/quetchu" "$@"
R
    chmod +x "$A/AppRun"
    tai() { curl -fsSL --retry 5 -o "$3" "$1"; echo "$2  $3" | sha256sum -c -; }
    tai https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0 dist/tam/appimagetool
    tai https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64 2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d dist/tam/runtime
    chmod +x dist/tam/appimagetool
    ARCH=x86_64 dist/tam/appimagetool --appimage-extract-and-run --no-appstream --runtime-file dist/tam/runtime "$A" "dist/quet-chu-$VER-linux-x64.AppImage" ;;
  Darwin)
    D=dist/tam/dmg/QuetChu.app/Contents; mkdir -p "$D/MacOS" "$D/Resources/engine"
    install -m 755 target/release/quetchu target/release/quetchu-cli "$D/MacOS/"
    strip -x "$D/MacOS/quetchu" "$D/MacOS/quetchu-cli"
    for e in "${bo_engine[@]}"; do cp -R "engine/$e" "$D/Resources/engine/"; done
    cp assets/quetchu.icns "$D/Resources/"
    sed "s/@VERSION@/$VER/g" dong-goi/Info.plist > "$D/Info.plist"
    giay_phep "$D/Resources/giay-phep" aarch64-apple-darwin
    # Chưa có tài khoản nhà phát triển Apple nên chỉ ký kiểu "ad hoc": đủ để chip Apple chịu chạy.
    find "$D/Resources/engine" -type f \( -name '*.dylib' -o -perm -u+x \) -exec codesign --force --sign - {} +
    codesign --force --sign - "$D/MacOS/quetchu-cli"
    codesign --force --sign - dist/tam/dmg/QuetChu.app
    codesign --verify --strict dist/tam/dmg/QuetChu.app
    ln -s /Applications dist/tam/dmg/Applications
    hdiutil create -quiet -volname "Quet Chu" -srcfolder dist/tam/dmg -format UDZO -ov "dist/quet-chu-$VER-macos-arm64.dmg" ;;
  *)
    D="dist/tam/Quet Chu"; mkdir -p "$D/engine"
    cp target/release/quetchu.exe target/release/quetchu-cli.exe "$D/"
    for e in "${bo_engine[@]}"; do cp -r "engine/$e" "$D/engine/"; done
    cp README.md "$D/"
    giay_phep "$D/giay-phep" x86_64-pc-windows-msvc
    rm -f "dist/quet-chu-$VER-windows-x64.zip"
    (cd dist/tam && 7z a -bso0 -tzip "../quet-chu-$VER-windows-x64.zip" "Quet Chu") ;;
esac
ls -l dist
