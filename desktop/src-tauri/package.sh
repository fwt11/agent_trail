#!/bin/sh
# Desktop 打包脚本：release 构建 + deb 包
# 用法：cd desktop/src-tauri && sh package.sh
#
# 发布约定：deb 产物随 GitHub Release 发布时打 `desktop-v$VERSION` tag
# （Python 版用裸 vX.Y.Z；应用内更新检查 src/update.rs 只认 desktop- 前缀）
set -e
cd "$(dirname "$0")"

TC=${CARGO:-cargo}
VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
VERSION=${VERSION:-0.1.0}
echo "=== Release build (v$VERSION) ==="
# --target-dir 必须显式指定：默认写 target/，而下方打包取 target-v2/——
# 曾因此把旧二进制静默打进新版本 deb（0.2.8 首次打包踩坑）
"$TC" build --release --target-dir target-v2
BIN=target-v2/release/session-trail-desktop
test -f "$BIN" || { echo "binary not found: $BIN"; exit 1; }
# 二进制必须比 Cargo.toml 新（防旧二进制静默入包；改版本后必须重新构建）
test "$BIN" -nt Cargo.toml || { echo "STALE BINARY: $BIN older than Cargo.toml — refusing to package"; exit 1; }

# --- deb 包 ---
PKG_DIR=target-v2/deb-pkg
rm -rf "$PKG_DIR"
mkdir -p "$PKG_DIR/DEBIAN" \
    "$PKG_DIR/usr/bin" \
    "$PKG_DIR/usr/share/applications" \
    "$PKG_DIR/usr/share/icons/hicolor/128x128/apps" \
    "$PKG_DIR/usr/share/icons/hicolor/256x256/apps" \
    "$PKG_DIR/usr/share/doc/session-trail-desktop"

cp "$BIN" "$PKG_DIR/usr/bin/session-trail-desktop"
chmod 755 "$PKG_DIR/usr/bin/session-trail-desktop"
cp icons/128x128.png "$PKG_DIR/usr/share/icons/hicolor/128x128/apps/session-trail-desktop.png"
cp icons/128x128@2x.png "$PKG_DIR/usr/share/icons/hicolor/256x256/apps/session-trail-desktop.png"

cat > "$PKG_DIR/usr/share/applications/session-trail-desktop.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Agent 足迹
GenericName=跨 Agent 工作台
Comment=本地 Agent 工作台：会话时间线、应用内对话、全文检索、附件与审批
Exec=session-trail-desktop
Icon=session-trail-desktop
Terminal=false
Categories=Development;Utility;
Keywords=agent;workbench;chat;timeline;trail;coding-agent;
StartupWMClass=session-trail-desktop
EOF

cat > "$PKG_DIR/DEBIAN/control" <<EOF
Package: session-trail-desktop
Version: $VERSION
Section: devel
Priority: optional
Architecture: amd64
Depends: libwebkit2gtk-4.1-0, libgtk-3-0, libsoup-3.0-0, libjavascriptcoregtk-4.1-0
Maintainer: fwt11 <wutong.feng@qq.com>
Description: Agent 足迹 — 跨 Agent 工作足迹时间线（Tauri 桌面版）
 本地 Agent 工作台：多 Agent 会话时间线、应用内对话（kimi/claude/codex 等）、
 全文检索、技能管理、附件与审批。Rust + Tauri v2 单二进制，无 Python 依赖。
EOF

cat > "$PKG_DIR/DEBIAN/postinst" <<'EOF'
#!/bin/sh
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database /usr/share/applications 2>/dev/null || true
fi
if command -v update-icon-cache >/dev/null 2>&1; then
    update-icon-cache /usr/share/icons/hicolor 2>/dev/null || true
fi
EOF
chmod 755 "$PKG_DIR/DEBIAN/postinst"

strip "$PKG_DIR/usr/bin/session-trail-desktop" 2>/dev/null || true
dpkg-deb --build --root-owner-group "$PKG_DIR" "target-v2/session-trail-desktop_${VERSION}_amd64.deb"
echo "=== deb 包 ==="
ls -lh "target-v2/session-trail-desktop_${VERSION}_amd64.deb"
echo "安装：sudo dpkg -i target-v2/session-trail-desktop_${VERSION}_amd64.deb"
