# 寻迹（Xunji）

用一句话找到电脑里的文件。寻迹是一个 **Windows 本地文件搜索工具**：选择文件夹，在本机建立索引，然后按关键词或自然语言描述搜索。默认情况下数据只保存在本机，不需要账号，也不会上传文件内容。

> 当前版本是一个可运行的纵向切片：目录扫描、文本与 OCR 提取、中文全文检索、本地语义搜索、图片内容识别、实时文件监听与索引增量更新、文件操作已经打通。

![寻迹界面预览（演示数据）](docs/screenshot.png)

## 现在能做什么

- 选择多个文件夹作为索引范围，随时添加或移除（移除索引不会删除原始文件）。
- 解析并索引：
  - PDF（文本层按页提取；没有文本层的扫描页会渲染后 OCR，结果保留页码）
  - DOCX、Excel（XLSX/XLS/XLSM/XLSB/ODS，按文件内容识别，兼容把旧版 XLS 命名为 XLSX 的文件）、PPTX
  - TXT、Markdown、CSV、JSON、LOG、HTML
  - 图片（JPG/JPEG、PNG、BMP、WebP、GIF、TIFF）的本地文字识别
- 图片内容识别（在「图片识别」设置中切换）：
  - 本地模式（默认）：内置 Chinese-CLIP ViT-B/16 量化模型，把图片画面编码为向量，用“猫”“雪山湖边”“聊天截图”等中文画面描述搜图；不生成文字描述，完全离线。“蓝色背景”这类背景色查询还会结合图片边缘主色，避免纯语义模型对背景颜色不敏感。
  - 云端模式：调用 OpenAI 兼容的视觉接口生成中文图片描述，写入全文和向量索引；需要填写 API 地址、模型名称和 API Key，图片会发送到该服务。
- 图片语义结果是补充项：文字/OCR 已有结果时，只有查询明确在找图片（如“图片”“照片”“截图”）或指定背景色时才追加图片结果；没有文字结果时才用图片语义兜底，避免相似截图淹没普通文字搜索。
- 文本编码自动处理：UTF-8、UTF-8 BOM、UTF-16LE/BE；非 UTF-8 文本按 GB18030 回退，适配中文旧文件。
- 关键词与语义混合搜索：
  - 索引里同时包含文件名和正文；
  - 长词使用 SQLite FTS5 trigram 全文索引；
  - 一两个字的短词（如“合同”）自动回退到 LIKE 检索；
  - 内置 `bge-small-zh-v1.5` 量化语义模型，离线生成向量，关键词结果与语义结果融合排序，支持“上个月客户发的报价单”这类整句描述。
  - 同时比较片段和整份文档的平均语义：概念分散在多个章节、正文没有出现查询词的文件也可能命中；例如正文没写“简历”但包含教育经历、项目经历的简历文档。
- 时间与类型线索：支持“今年的文件”“上个月客户的报价单”“今年的图片”“2026年8月的日志”等说法，按文件修改时间和类型筛选。
- 增量索引：未变化的文件跳过；变动的文件重新解析；已删除的文件从索引中清理。
- 实时文件监听：基于 `notify` 递归监听已添加的文件夹，新增、修改、删除、重命名文件后自动更新索引；新建或移入的目录会做一次定向扫描；界面显示自动同步状态。
- OCR 使用本地 RapidOCR（PP-OCRv6 small 模型，ONNX），离线运行，模型随程序内置，不再依赖系统 OCR 语言包。升级 OCR 或语义能力后旧索引会在首次扫描时自动重建。
- 索引安全：默认跳过 `.git`、`node_modules`、`target`、`AppData` 等目录，超过 100MB 的文件不处理，空文件跳过。
- 双击结果打开文件，或“定位”到资源管理器中的所在位置。
- 默认离线运行：不包含遥测；只有主动启用云端图片识别后，图片才会发送到用户配置的云端服务。

## 还没实现

- 旧版 `.doc`，加密 PDF/Excel；手写体、低质量照片和复杂表格的 OCR 效果有限。
- 本地图片检索的效果取决于 Chinese-CLIP 对画面和中文描述的理解；云端图片识别的效果取决于所选服务和模型。切换图片识别方式后需要重新识别图片。
- 文件预览、按类型/时间筛选、自动更新、代码签名。

## 技术栈与目录

- 桌面壳：Tauri 2 + Rust
- 前端：React 19 + TypeScript + Vite
- 本地存储：SQLite（rusqlite，bundled），FTS5 trigram 全文索引
- Excel：calamine（按文件内容识别 XLSX/XLS/XLSM/XLSB/ODS）
- OCR：RapidOCR（PP-OCRv6 small）；扫描版 PDF 页面由 hayro 在本地渲染
- 语义搜索：fastembed + `bge-small-zh-v1.5`（量化 ONNX 模型，内置在程序中）
- 文件监听：notify（Windows 下使用 ReadDirectoryChangesW）
- 图片内容识别：Chinese-CLIP（量化 ONNX）+ 云端 OpenAI 兼容视觉接口（reqwest）
- 核心库：`core/`，不依赖 Tauri，可以单独测试和在 CLI 中运行

```text
.
├─ core/                     # 索引与搜索核心（Rust 库）
│  ├─ src/db.rs              # SQLite schema、目录记录、统计
│  ├─ src/extract.rs         # PDF/Office/文本提取
│  ├─ src/chunker.rs         # 文本切块
│  ├─ src/indexer.rs         # 扫描、增量更新、清理失效文件
│  ├─ src/search.rs          # FTS5 + LIKE 回退、片段与高亮定位
│  ├─ examples/cli.rs        # 不启动界面也能验证链路
│  └─ tests/pipeline.rs      # 索引/搜索/更新/删除测试
├─ src-tauri/                # Tauri 应用与命令
│  └─ src/commands.rs        # get_snapshot / add_root / start_index / search / open_file ...
├─ src/                      # React 界面
├─ scripts/dev.ps1           # 本机开发、构建、核心测试入口
└─ Cargo.toml                # Cargo workspace
```

### 数据放在哪

- Windows 正式版：Tauri 的 `app_data_dir`，通常为 `%APPDATA%\com.xunji.search\xunji.db`
- 开发/测试：设置环境变量 `XUNJI_DATA_DIR` 可以指定另一个数据目录，避免污染正式数据

当前索引库只包含文件名、路径、文件大小、修改时间、文本片段和统计信息；原始文件不会被修改。

## 本地开发

环境要求：

- Windows 10/11（需要 WebView2，Windows 11 通常自带）
- Node.js 20+ 与 npm
- Rust stable 工具链（MSVC）以及 Visual Studio Build Tools 的 C++ 编译工具

Chinese-CLIP 模型约 169MB，超过 GitHub 单文件限制，不随仓库提交。首次克隆后请先下载模型：

```powershell
node scripts/fetch-clip-model.mjs
```

安装前端依赖并启动：

```powershell
npm install
npm run tauri dev
```

如果 Rust 没有加入系统 PATH，或者希望自动加载 Visual Studio 编译环境，可以使用脚本：

```powershell
powershell -ExecutionPolicy Bypass -File scripts\dev.ps1
```

脚本会依次尝试：仓库上级目录 `.devtools` 中的本地 Rust 工具链、用户目录的 `%USERPROFILE%\.cargo\bin`，最后使用系统 PATH 里的 `cargo`。

`tauri dev` 启动的是开发模式，窗口依赖本地 Vite 服务；关闭终端后不能作为独立程序运行。需要直接双击运行或分发时，请使用下方的打包命令。

### 核心库测试

```powershell
cargo test -p xunji-core
# 或
powershell -ExecutionPolicy Bypass -File scripts\dev.ps1 -TestCore
```

### 不启动界面验证核心链路

```powershell
cargo run -p xunji-core --example cli -- index D:\your\documents
cargo run -p xunji-core --example cli -- search 报价单
cargo run -p xunji-core --example cli -- stats
```

默认数据库是当前目录下的 `xunji-dev.db`，可以用 `--db` 指定：

```powershell
cargo run -p xunji-core --example cli -- --db .\dev.db index .\sample-docs
```

### 打包 Windows 安装包

```powershell
powershell -ExecutionPolicy Bypass -File scripts\dev.ps1 -Build
```

或（Rust 已在 PATH 时）：

```powershell
npm run tauri build
```

产物在 `target/release/bundle/` 下。当前没有代码签名证书，首次运行会遇到 Windows SmartScreen 的“未知发布者”提示，这是预期行为。

### 国内网络提示

如果 `cargo` 拉取 crates.io 很慢，可以按需在 `%USERPROFILE%\.cargo\config.toml` 配置镜像（不是项目必需配置）：

```toml
[source.crates-io]
replace-with = "rsproxy-sparse"

[source.rsproxy-sparse]
registry = "sparse+https://rsproxy.cn/index/"
```

## 下一步

按当前产品计划，优先级如下：

1. **打包与桌面体验**：生成 Release 安装包、应用图标、单实例、系统托盘、全局快捷键。
2. **搜索质量调优**：用真实查询验证语义召回率、相似度阈值和排序效果。
3. **用户验证**：拿真实用户验证付费意愿和搜索体验，再决定文件预览等附加功能。

在功能继续增加之前，建议先验证前文的付费意愿目标（早鸟预售 20 单）。
