#!/usr/bin/env bash
# Lints the Windows and Linux code from macOS. Nothing is linked, so stubs stand in for windres and the GTK stack.
set -euo pipefail

cd "$(dirname "$0")/../src-tauri"
stubs="$PWD/target/cross-stubs"
mkdir -p "$stubs"

cat > "$stubs/windres" <<'EOF'
#!/bin/sh
for a in "$@"; do [ "$a" = "-V" ] && { echo "GNU windres (stub)"; exit 0; }; done
prev=""; for a in "$@"; do [ "$prev" = "--output" ] && : > "$a"; prev="$a"; done
exit 0
EOF
chmod +x "$stubs/windres"

for lib in atk cairo cairo-gobject dbus-1 gdk-3.0 gdk-pixbuf-2.0 gdk-x11-3.0 gio-2.0 glib-2.0 gobject-2.0 \
  gtk+-3.0 javascriptcoregtk-4.1 libsoup-3.0 pango webkit2gtk-4.1; do
  printf 'Name: %s\nDescription: stub\nVersion: 99.0\nLibs:\nCflags:\n' "$lib" > "$stubs/$lib.pc"
done

rustup target add x86_64-pc-windows-msvc x86_64-unknown-linux-gnu
for features in "" probe; do
  RC="$stubs/windres" \
    cargo clippy --target x86_64-pc-windows-msvc --all-targets --features="$features" -- -D warnings
  PKG_CONFIG_ALLOW_CROSS=1 PKG_CONFIG_PATH="" PKG_CONFIG_LIBDIR="$stubs" \
    cargo clippy --target x86_64-unknown-linux-gnu --all-targets --features="$features" -- -D warnings
done
