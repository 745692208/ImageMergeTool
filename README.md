# LS Image Tool

LS 图像小工具是一款用 Rust 编写的 Windows 桌面工具，支持横向拼接图片、分离通道、合并通道和反转法线贴图的 G 通道。

![反转法线贴图的 G 通道](res/preview.png)

## 开始使用

双击 `LS 图像小工具.exe` 即可使用，无需安装 Rust。程序使用 Windows 系统字体，默认窗口为 400 × 246。点击顶部标签切换工具，每个工具单独保留本次打开的素材列表。手动分配通道或查看缩略图时，窗口会临时增加 114 像素高度。

- **直接处理**　默认勾选「拖入即处理」。将文件或文件夹拖进窗口会立即处理本次拖入的内容。文件夹仅扫描当前层。
- **先检查再处理**　取消勾选「拖入即处理」，或点击「选择图片」和旁边的文件夹图标。点击「已选」展开缩略图，双击查看原图，拖动调整顺序，再按右下角按钮执行。移出列表不会删除磁盘文件。
- **快捷键**　`Ctrl+O` 选择图片，`Ctrl+Enter` 执行，`Ctrl+B` 收起或展开缩略图，`Delete` 移除选中项。标题栏的图钉可以置顶窗口。
- **结果位置**　处理完成后点击底部文件夹图标，或从标题栏的设置菜单查看「最近输出」。所有工具遇到重名都会加序号。

## 四个工具

### 拼接图片

至少需要两张图片。按列表顺序横向拼接，等比缩放至统一高度。可选择 JPG 或 PNG，设置常用名称、日期、序号和 New 子文件夹。跨目录选择文件时，结果放在首张图片所在目录。一次拖入多个文件夹时，每个文件夹分别拼接。「更多」可设置完成后打开文件夹或删除原图。仅当勾选「拼接后删除原图」并确认后，成功拼接的源文件才会被永久删除。

### 分离通道

选择要导出的 R、G、B、A 通道。每个通道生成一张独立灰度图，例如 `Stone_R.png`。可跟随原格式或统一保存为 PNG。需要精确保留通道数值时请选择 PNG。

### 合并通道

- **自动匹配**　同目录下的 `Stone_R.png`、`Stone_G.png`、`Stone_B.png` 合成为 `Stone_Merged.png`。有 `Stone_A.png` 时保留透明度。支持同时处理多组。
- **手动指定**　点击每行或直接拖图到对应行，选择读取灰度或指定的 R、G、B、A 源通道，确认后另存为 PNG。没有通道后缀的图片可先在手动区核对顺序。

通道图片必须同尺寸。缺少 RGB、同一通道有多个文件或尺寸不符的组会提示并跳过，不影响其他组。

### 反转 G 通道

按 `G = 255 - G` 转换 8 位彩色法线贴图，保留 R、B 和透明度。统一输出无损 PNG。文件夹批处理会跳过已生成的反转贴图，可以直接选中结果文件再次反转。

| 添加 _FlipG 后缀 | 新建 FlipG 文件夹 | 输入 Stone.png 时的输出 |
| --- | --- | --- |
| 是 | 否 | `Stone_FlipG.png` |
| 否 | 是 | `FlipG/Stone.png` |
| 是 | 是 | `FlipG/Stone_FlipG.png` |
| 否 | 否 | `Stone_01.png` |

## 格式与配置

支持 PNG、JPG、JPEG、TGA、BMP、TIFF 和 8 位 PSD（支持 8 位 RGB/RGBA、灰度、索引色及常规/RLE 压缩，需开启「最大化兼容」包含合成图像；分离通道时 PSD 自动输出 PNG；含透明画布的 PSD 按 Photoshop 合成透明度反混合，独立 Alpha 通道保留原值；暂不支持 PSB、16/32 位、ZIP 压缩、CMYK 或额外专色通道）。通道处理使用 8 位数据。偏好设置保存到「文档」下的 `LS_Toolkit/LS图像小工具-Rust.json`，首次启动会尝试从同一目录中的 `LS图像小工具.json` 导入已有设置。点击标题栏的齿轮可打开配置文件夹。

## 从源码构建

在 Windows x64 上使用 Rust stable 和 PowerShell 7。MSVC 工具链需要 Visual Studio C++ 生成工具和 Windows SDK，GNU 工具链需要 MinGW-w64 binutils。脚本优先使用系统 Cargo，也支持放在 `%LOCALAPPDATA%\LS_ImageTool\rust-dev` 的本机工具链。

在仓库根目录运行以下命令，执行测试并生成 `dist/LS 图像小工具.exe`。

```powershell
pwsh -File .\build.ps1 -Test
```

去掉 `-Test` 可直接打包。使用系统 Cargo 时，也可以运行 `cargo test --locked` 和 `cargo build --release --locked`。Cargo 的默认构建目录是 `target/`。`dist/` 和 `target/` 都不会提交到 Git。

## 源码

- `src/main.rs`、`src/ui.rs` 和 `src/app.rs` 负责启动、窗口布局、拖放和后台任务。
- `src/imaging.rs`、`src/psd.rs` 和 `src/batch.rs` 负责图像处理、8 位 PSD 解析、自动配组和批量执行。
- `src/settings.rs` 管理偏好设置，`src/tests.rs` 包含图像和界面测试。
- `build.rs` 和 `resources.rc` 将应用图标及版本信息写入 Windows 可执行文件。

## 许可

[MIT](LICENSE)
