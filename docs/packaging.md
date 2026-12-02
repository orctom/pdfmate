# 打包与分发指南

`pdfmate` 是 Rust + eframe(glow) GUI 应用，MuPDF 通过 `mupdf-sys` 从源码编译并静态链接，产物基本自包含。

## 各平台产物形态

| 平台 | 产物 | 工具 |
|---|---|---|
| macOS | `PdfMate.app`（universal：Intel + Apple Silicon） | `scripts/dist-macos.sh`（lipo + Info.plist + codesign） |
| Windows | `pdfmate.exe`（可再打包安装器） | `cargo build --release`；安装器可用 WiX(`cargo wix`) / Inno Setup / NSIS |
| Linux | `.deb`（也可做 AppImage） | `cargo deb`；AppImage 用 linuxdeploy |

## 通用前置条件

- Rust stable（`rustup update stable`）
- **CMake**（`mupdf-sys` 构建内嵌 MuPDF 源码必需）
- 如构建报汇编器缺失（个别平台优化路径），安装 NASM

## macOS

```bash
./scripts/dist-macos.sh
# 产物：dist/macos/PdfMate.app 与 PdfMate-<version>-macos-universal.zip
```

- 脚本分别编译 `aarch64-apple-darwin` 与 `x86_64-apple-darwin`，用 `lipo` 合成 universal。
- 默认 ad-hoc 签名（`codesign --sign -`），本机可用；分发需正式签名 + 公证：

```bash
MACOS_IDENTIFY="Developer ID Application: 你的名字 (TEAMID)" ./scripts/dist-macos.sh
xcrun notarytool submit dist/macos/PdfMate-*.zip --apple-id ... --team-id ... --password ... --wait
xcrun stapler staple dist/macos/PdfMate.app
```

- 应用图标：`assets/` 下已包含生成好的图标（`icon.png` / `icon.icns` / `icon.ico` / `icon_256.png`），脚本会自动打包并写入 `CFBundleIconFile`。
- **更换图标**：
  1. 把你的设计图保存为 `assets/icon_source.png`（建议正方形、1024×1024）；
  2. 运行 `python3 scripts/make_icon_assets.py` —— 检测到 `icon_source.png` 就以它为源图，自动生成 `icon.png`（1024）、`icon_256.png`、`icon.icns`、`icon.ico`；
  3. 重新打包即生效（`./scripts/dist-macos.sh` / `cargo build --release` / `cargo deb`）。
  - 没有 `icon_source.png` 时，脚本会绘制内置占位图标。
- 开发模式（`cargo run`）下 Dock 图标为系统默认；打包后的 `.app` 才显示自定义图标。

## Windows

在 Windows 机器（MSVC 工具链 + CMake）上：

```powershell
cargo build --release
# 产物：target\release\pdfmate.exe（release 已隐藏控制台窗口；
# exe 图标来自 assets/icon.ico，由 build.rs 通过 winresource 嵌入）
```

单文件 exe 即可运行；要安装器则任选：

- `cargo install cargo-wix && cargo wix init && cargo wix`（生成 .msi）
- Inno Setup / NSIS 脚本包一个 exe + 开始菜单快捷方式

交叉编译 Windows 不推荐（mupdf C 构建复杂），建议在 Windows 或 CI 上构建。

## Linux

```bash
cargo install cargo-deb --locked
cargo deb
# 产物：target/debian/pdfmate_<version>_amd64.deb
```

`Cargo.toml` 已带 `[package.metadata.deb]`（依赖：libgl1、libxkbcommon0、libwayland-client0、libx11-6），
并附带桌面文件（`assets/pdfmate.desktop`）与应用图标（hicolor 256/1024），安装后在应用列表可见。

AppImage（面向多发行版，规避 glibc 差异）：

```bash
cargo build --release
mkdir -p AppDir/usr/bin && cp target/release/pdfmate AppDir/usr/bin/
linuxdeploy-x86_64.AppImage --appdir AppDir --output appimage
```

## CI（GitHub Actions）

`.github/workflows/release.yml` 已配置三平台矩阵：打 `v*` tag 或手动触发后，
自动上传各平台产物（macOS universal zip、Windows exe、Linux deb）到 Actions Artifacts。

## 常见问题

- **版本号**：统一在 `Cargo.toml` 的 `version`，脚本从其中读取。
- **bundle 标识**：`Cargo.toml` 的 `[package.metadata.bundle] identifier`。
- **macOS 标题栏**：应用使用 fullsize content view（`src/main.rs`），`.app` 内运行与 `cargo run` 行为一致。
