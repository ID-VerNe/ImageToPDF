# ImageToPDF（Rust 重制版）

把「宁格思 · 图片转PDF」重做成 Rust 工程：一个渲染内核 + 一个 CLI + 一个 GUI，不再依赖原版的 `Image2PDF.dll` / `pdflib.dll`。

原版引擎确实在 `Image2PDF.dll` 里，但它是 32 位 C++ 虚表对象接口，底层还绑着 PDFlib 9 商业库，复用成本高于重写，所以这里走原生实现（纯 Rust 写 PDF），只保留一个 ABI 探针做对照。

![界面截图](docs/screenshot.png)

## 目录

```
crates/
  img2pdf-core/    渲染内核：图片解码、页面计算、PDF 写入、书签、字体子集、水印
  img2pdf-cli/     命令行 img2pdf.exe
  img2pdf-gui/     图形界面 img2pdf-gui.exe（egui）
  img2pdf-legacy/  原版 Image2PDF.dll 的 ABI 探针（32 位专用，可选）
assets/            图标
packaging/         绿色版里的「使用说明.txt」
tools/package.ps1  打包脚本 → dist\ImageToPDF
docs/              文档配图
samples/           测试图片
```

## 构建

```powershell
cargo build --release -p img2pdf-cli
cargo build --release -p img2pdf-gui

# 产物
# target\release\img2pdf.exe
# target\release\img2pdf-gui.exe
```

## CLI

```powershell
# 整个目录合成一个 PDF（自然排序：page2 在 page10 前面）
img2pdf -o 相册.pdf .\photos

# A4、留边距、加元信息
img2pdf -o out.pdf --page a4 --margin-v 12 --margin-h 10 `
       --title "2026 春游" --author "VerNe" .\photos

# 双页、横板、JPEG 质量 80
img2pdf -o out.pdf --page a3 --landscape --double --quality 80 *.jpg

# 文字水印（中文可用，支持 %FileName% / %NUMBER%）
img2pdf -o out.pdf --watermark "内部资料 第%NUMBER%页" --watermark-opacity 0.35 *.jpg

# 指定水印字体（默认自动挑系统里的等线/黑体）
img2pdf -o out.pdf --watermark "样张" --watermark-font C:\Windows\Fonts\simhei.ttf *.jpg

# 图片水印（PNG 透明通道保留，可平铺）
img2pdf -o out.pdf --image-watermark logo.png --image-watermark-width 30 --image-watermark-opacity 0.25 `
       --image-watermark-rotate 15 --image-watermark-tile *.jpg

# 机器可读输出
img2pdf -o out.pdf --json .\photos
```

`--page` 取值：`image/a1/a2/a3/a4/a5/a6/b5/letter/legal/ledger/11x17`。
`--encode` 取值：`keep/jpeg/jpeg-gray/png`。
`--watermark-font`：`.ttf/.ttc`，None 时按 `Deng.ttf → simhei.ttf → msyh.ttc → simsun.ttc` 顺序找。
图片水印的其余参数：`--image-watermark-opacity/--image-watermark-x/--image-watermark-y/--image-watermark-gap`。

## GUI

双击 `img2pdf-gui.exe`：添加图片/文件夹 → 上下调整顺序 → 右侧调页面、编码、元信息、水印 → 底部选输出路径 → 开始转换（Ctrl+Enter 也行）。

也可以带参启动：`img2pdf-gui.exe --watermark "内部资料" D:\照片`。

界面字体从 `C:\Windows\Fonts` 自动挑（`Deng.ttf` / `simhei.ttf` / …），不需要额外字体文件。文字水印在 PDF 里嵌入的是**字体子集**（只保留用到的字形，通常几十 KB），所以中文能正常显示、也能复制检索。

## 打包

```powershell
powershell -ExecutionPolicy Bypass -File tools\package.ps1
```

产出 `dist\ImageToPDF\`（`img2pdf.exe` + `img2pdf-gui.exe` + `使用说明.txt`），绿色版直接拷走就能用；exe 自带图标与版本信息（`winresource` 写资源）。

## 对照原版

| 功能 | 原版 | 本工程 |
|---|---|---|
| 页面大小（图片/A1–A6/B5/Letter/Legal/Ledger/11×17） | ✅ | ✅ |
| 横板 / 双页 / 适合页面 / 自动旋转 | ✅ | ✅ |
| 水平 / 垂直边距 | ✅ | ✅ |
| DPI、JPEG 压缩率、最大宽高 | ✅ | ✅ |
| 不更改编码（JPEG 直通，不二次压缩） | ✅ | ✅ |
| PDF 标题/主题/作者/创建者/关键字 | ✅ | ✅ |
| 书签（每页一条） | ✅ | ✅ |
| 文字水印（颜色/字号/位置/透明度/变量） | ✅ | ✅（含中文，TTF 子集） |
| 图片水印 | ✅ | ✅（PNG 透明、平铺、旋转、透明度） |
| EXIF 方向自动校正 | ✅ | ✅ |
| 图片列表拖动排序 | ✅ | ✅（↑↓ 按钮） |
| 命令行批处理 | ❌（只有 `/makepdf` 弹窗模式） | ✅ |
| 64 位 / 无 VC9 运行时依赖 | ❌ | ✅ |

## 已知限制

- **HEIC/AVIF**：`image` crate 不默认支持，需另挂解码器。
- **PDF/A、加密、签名**：原版也没有，未实现。

## 测试

```powershell
cargo test -p img2pdf-core
img2pdf -o samples\out.pdf samples\page1.jpg samples\page2.jpg samples\page3.jpg
pdfinfo samples\out.pdf
pdftoppm -png -r 50 -f 1 -l 1 samples\out.pdf samples\preview
```

## 说明

Windows 专用（`build.rs` 用 `winresource` 写图标和版本信息，非 Windows 会自动跳过）；界面与图标资源随仓库提供，仅依赖 crates.io 上的公开 crate。

仓库未附开源许可证。
