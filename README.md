# 折页（Zheye）

折页是一款用 **Rust + 原生平台界面（macOS AppKit / Windows Win32）** 开发的轻量本地桌面效率工具集，集**剪贴板历史、屏幕截图/滚动截图、标注、桌面钉图、实时取色器、本机文字提取、AI 读图/翻译/总结**于一体。

> 支持 **macOS 14+** 与 **Windows x64**（Windows 版说明见 [docs/windows.md](docs/windows.md)）。核心逻辑（UI、SQLite 存储、AI 参数与用量统计、配置备份、长图拼接）为跨平台 Rust 实现。

### 📦 下载安装

前往 [GitHub Releases](https://github.com/torysuper/zheye/releases) 下载最新版本：

| 平台 | 文件 | 说明 |
| --- | --- | --- |
| macOS | `zheye-macos.zip` | 解压后把 `折页.app` 拖入「应用程序」目录 |
| Windows | `zheye-windows-x64.exe` / `zheye-windows-x64.zip` | 单文件绿色版，纯静态 CRT，无需安装运行库 |
| 校验 | `SHA256SUMS.txt` | 各安装包的 SHA-256 校验值 |

应用内「偏好设置 → 剪贴板 → 版本与更新」支持一键检查 GitHub Release、自动下载、SHA-256 校验并原地更新重启。

---

## ✨ 功能特性

### 1. 剪贴板历史
- **底部横向铺满面板**：支持鼠标、方向键、回车快速取回，或 `⌘1`–`⌘9` 秒取前九张卡片。
- **智能置顶（MRU 去重）**：从历史取回的内容自动浮到最前且不产生重复记录；每次呼出默认选中最新一条（固定面板或搜索态除外）。
- **静默一体化搜索**：呼出后直接打字（支持**中文输入法首字直入**，无闪烁光标干扰）即可展开搜索框过滤，也可按 `⌘F` 或点击放大镜激活。
- **来源识别与图片缩略图**：卡片左上角显示类型标签与来源应用图标（悬停查看来源）；复制的文件如果是图片，自动展示缩略图，同时自动解析访达的 `file:///.file/id=...` 文件引用和 `file://localhost/` 路径。
- **自定义分组与收藏**：行内创建分组标签、长按拖动排序、长按自定义标签浮出删除按钮（支持短暂撤销）；将卡片拖到自定义分组后，即使普通历史过期清理也能继续保留。
- **卡片备注与 `#标签`**：按 `⌘E`（Windows 为 `Ctrl+E`）为卡片添加单条备注，例如 `#预发 #MySQL 跳板机只读节点`。备注中的 `#标签` 会自动渲染成彩色胶囊，其余文字作为单行摘要展示，悬停可看完整内容；编辑时 `Enter` 保存、`Shift+Enter` 换行、`Esc` 取消。备注内容会参与搜索，且带备注的卡片不会被自动过期清理或条数上限淘汰。
- **本地存储**：使用嵌入式 SQLite（WAL），默认后台记录开启，保留最近 100 条 / 30 天（可配置）。

### 2. 截图、滚动截图与标注
- **无动画瞬切选区**：默认通过 `⌥⇧S`（可自定义）进入截图选区，支持直接截取折页自身窗口与桌面钉图。
- **实时取色器**：选区左上角实时显示 `[■] #RRGGBB · W × H`（sRGB 色彩空间），移动光标即时更新，按 `C` 一键复制 Hex 色值。
- **完整标注工具**：移动/调整选区（`V`）、矩形（`R`）、箭头（`A`）、直线（`L`）、画笔（`P`）、记号笔（`H`）、涂抹马赛克（`M`）、文字（`T`），支持 `[` / `]`（兼容中英文输入法，按住 `Shift` 加倍步长）实时调节粗细/字号并与滑块同步；工具条按钮带悬停反馈动效。
- **本机 Live Text 文字提取**：选区按 `O` 使用 macOS Vision 引擎离线识别图中文字，支持按字符拖选、双击选词、全选与 `⌘C` 复制为纯文本（不会误复制整张图片），也可转为文字便签。
- **滚动长图**：框选后、标注前按 `G` 启动纵向滚动截图，向下延长、回滚缩短、支持暂停/编辑/钉图/另存/复制。
- **文件名模板与保存**：支持配置默认导出目录、PNG / JPEG 格式与文件名模板（默认 `折页_$yyyy-MM-dd_HH-mm-ss$`，实时预览）。

### 3. 桌面钉图与文字便签
- **截图直接钉住（`⌘T`）**：按原坐标与显示尺寸无损钉住，保留可编辑标注层；再次聚焦显示同一条工具条，`Tab` 显隐，`Esc` 关闭。
- **全局显隐钉图**：可单独绑定全局快捷键一键隐藏/显示所有桌面钉图与便签。
- **文字与文件钉**：从历史按 `⌘T` 钉图、钉文件（双击用默认应用打开）或钉为可编辑文字便签（工具条提供纯图标「存入历史」，悬停显示提示）。

### 4. AI 助手（多模态读图 / 文本处理）
- **统一内联图标栏**：点击截图、钉图或便签工具条上的 ✨ 按钮，在工具条下方原地展开图标子栏（**识别、翻译、提取、总结**），不弹出阻塞菜单、不干扰快捷键。
- **Markdown 结果便签**：AI 生成的结果自动以原生富文本样式渲染标题、加粗、行内代码、代码块和列表。
- **双协议与独立参数**：支持 **MiniMax（Anthropic Messages）** 及 OpenAI / DeepSeek / Ollama 等 **Chat Completions** 兼容接口；文本与图片任务独立配置思考深度、最大输出、超时与采样参数，支持自定义提示词。
- **读图压缩与提速**：复用 HTTP 长连接，读图前等比缩放至长边 ≤ `2048 px`；小图（≤ `512 KB`）保留 PNG，大图自动转为 JPEG（质量 `0.88`）。
- **用量与耗时统计**：进度浮窗实时显示耗时，请求完成后记录 Token 明细与请求耗时至「偏好设置 → AI → 用量记录」。
- **失败重试与凭据保护**：请求失败/超时浮窗提供「重试」按钮；API 密钥按接口地址使用 AES-256-GCM 加密存放在应用数据目录 `credentials/` 下。
- **本机 OCR 预处理**：可开启「实验性 · 图片先本地 OCR 再调 AI」，图片翻译、提取、总结、识别时先用本机 OCR 取字再调用文本模型，提速并节省 Token，无文字时自动回退多模态读图。

### 5. 外观与桌面集成
- **外观模式**：支持 **跟随系统 / 浅色 / 深色** 三态切换（直接读取 macOS 系统外观偏好）。
- **三套苹果风配色**：内置 **原生石墨**、**极简黑白**、**温润纸感**，同步作用于偏好设置、历史面板与原生 AppKit 工具条。
- **菜单栏常驻与 Dock 控制**：可关闭 Dock 图标仅在菜单栏常驻；打开偏好设置时自动在 Dock 显示图标方便切回，关闭后自动恢复。补全了标准 macOS 左上角菜单（关于、偏好设置 `⌘,`、隐藏、退出及编辑快捷键）。
- **开机自启**：优先使用 `SMAppService.mainApp`，本地 ad-hoc 签名失败时自动回退为用户级 `LaunchAgent`。
- **完整配置备份**：支持导出 / 导入 JSON 配置文件（包含快捷键、主题、模板、AI 参数、提示词与当前接口 API 密钥；导出文件权限为 `0600`），并提供「打开目录」快捷入口。

---

## ⌨️ 使用说明与常用快捷键

### 全局快捷键（可在「偏好设置 → 快捷键」自定义或清除）
| 操作 | 默认快捷键 |
| --- | --- |
| 呼出剪贴板历史 | `⌥⇧V` |
| 开始截图 | `⌥⇧S` |
| 隐藏 / 显示所有钉图 | 未绑定（可按需录入） |

> 录入快捷键时会自动暂停现有全局热键，并提供修饰键锁存宽限期，无需严格同一瞬间按下。

### 剪贴板历史面板
| 操作 | 快捷键 / 交互 |
| --- | --- |
| 直接搜索 | 呼出后直接输入（支持中文拼音首字）或按 `⌘F` |
| 切换卡片 | `←` / `→` |
| 切换分组 | 轻敲 `Tab` / `Shift+Tab` 循环切换；按住 `Tab` 浮现 `1`–`9` 数字角标，再按数字直达对应分组 |
| 取回并置顶 | `↵` / 点击卡片 / `⌘1`–`⌘9` |
| 编辑卡片备注 | `⌘E`（`Enter` 保存、`Shift+Enter` 换行、`Esc` 取消） |
| 钉到桌面 | `⌘T` |
| 清空搜索 / 隐藏面板 | `Esc` |

### 截图与钉图
| 操作 | 快捷键 |
| --- | --- |
| 移动 / 矩形 / 箭头 / 直线 / 画笔 / 记号笔 / 马赛克 / 文字 | `V` / `R` / `A` / `L` / `P` / `H` / `M` / `T` |
| 调节粗细 / 字号（`Shift` 加倍步长） | `[` / `]`（中英文输入法通用） |
| 撤销 / 重做 | `⌘Z` / `⇧⌘Z` |
| 取色（复制 `#RRGGBB`） | `C` |
| 启动滚动截图（标注前） | `G` |
| 复制 / 另存为 / 钉到桌面 / 取消 | `↵` / `⌘S` / `⌘T` / `Esc` |
| 本机 Live Text 文字提取 | `O`（按字符拖选 / 双击选词，`⌘C` 复制文字） |

> 首次截图需要在 macOS「系统设置 → 隐私与安全性 → 录屏与系统音频录制」授予权限。如果使用无固定证书的 ad-hoc 签名重装后权限失效，可执行 `tccutil reset ScreenCapture io.zheye.desktop` 后重新授权。

---

## 🛠️ 开发与打包

### 环境准备
项目使用 [mise](https://mise.jdx.dev/) 管理 Rust 工具链：

```sh
mise install
```

### 运行测试
```sh
# Rust 单元测试
mise exec -- cargo test --locked

# macOS 原生 AppKit 回归测试
mise exec -- sh tests/native.sh
```

### 构建与打包 macOS 应用
```sh
# 构建 Release .app 包（输出至 target/macos/折页.app）
mise run macos-app --release

# 安装到 /Applications 并启动
rm -rf "/Applications/折页.app"
cp -R "target/macos/折页.app" "/Applications/折页.app"
open "/Applications/折页.app"
```

- **签名说明**：[packaging/bundle-macos.sh](packaging/bundle-macos.sh) 会优先使用 `ZHEYE_SIGN_IDENTITY` 环境变量指定的签名证书；未指定时自动选用本机第一个有效的 `Apple Development` 证书并启用 Hardened Runtime（避免每次重打包丢失录屏权限）；若本机无证书则自动回退为 ad-hoc 签名。CI 中使用 ad-hoc 签名（`ZHEYE_SIGN_IDENTITY="-"`）。
- **Windows 打包**：参见 [docs/windows.md](docs/windows.md)，或运行 `powershell -ExecutionPolicy Bypass -File packaging\bundle-windows.ps1` 生成本地安装包。
- **GitHub 自动发版**：修改 `Cargo.toml` 的 `version` 并推送 `v*` 标签（如 `git tag v0.2.0 && git push origin v0.2.0`），[.github/workflows/release.yml](.github/workflows/release.yml) 会自动在对应平台构建、生成 `SHA256SUMS.txt` 并发布 GitHub Release。发版前需在仓库 `Settings → Actions → General → Workflow permissions` 开启 `Read and write permissions`。
- **开发数据隔离**：可通过环境变量 `ZHEYE_DATA_DIR=/path/to/dir` 指定独立的开发/测试数据目录，避免影响日常数据。
- **文档参考**：更多架构与平台权限约定见 [docs/design.md](docs/design.md) 与 [docs/windows.md](docs/windows.md)。

---

## 🙏 参考与致谢

折页在交互设计和平台实现上参考并受益于以下优秀产品与开源项目：

- [Snipaste](https://github.com/Snipaste/feedback/wiki/Getting-Started) — 截图流程、标注与桌面贴图交互参考
- [PasteEasy](https://apps.apple.com/cn/app/pasteeasy/id1554034946) — 底部横向剪贴板历史卡片与键盘快速取回参考
- **KaCa** — 纵向滚动截图与长图编辑流程参考
- [egui / eframe](https://github.com/emilk/egui) — 跨平台 GUI 框架
- [global-hotkey](https://github.com/tauri-apps/global-hotkey) & [tray-icon](https://github.com/tauri-apps/tray-icon) — 全局快捷键与系统托盘能力
- [rusqlite](https://github.com/rusqlite/rusqlite)、[ring](https://github.com/briansmith/ring)、[image](https://github.com/image-rs/image)、[blake3](https://github.com/BLAKE3-team/BLAKE3) — 本地存储、加密、图像处理与摘要计算
- Apple **ScreenCaptureKit**、**AppKit**、**ServiceManagement** — macOS 原生截图、窗口、输入与登录项框架
