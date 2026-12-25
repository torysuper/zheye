# 折页 Windows 版

此分支面向 Windows x64，已对齐 macOS 版的完整核心功能：**剪贴板历史、屏幕截图与窗口推荐、实时取色、标注画布、滚动长图、桌面钉图/便签/文件钉、本机离线文字提取（含实验性 OneOCR）、AI 多模态与文本助手、配置备份与系统集成**。

## 使用与快捷键

运行 `zheye.exe` 后程序常驻系统托盘：左键单击托盘图标呼出/收起剪贴板历史，右键托盘图标可截图、打开偏好设置或退出。

### 全局快捷键（可在「偏好设置 → 快捷键」自定义）
| 操作 | 默认快捷键 |
| --- | --- |
| 呼出剪贴板历史 | `Alt+Shift+V` |
| 开始截图 | `Alt+Shift+S` |
| 隐藏 / 显示所有钉图 | 未绑定（可按需录入） |

### 剪贴板历史面板
| 操作 | 效果 |
| --- | --- |
| 直接打字或 `Ctrl+F` | 静默搜索历史（支持中文输入法） |
| `←` / `→` | 切换卡片 |
| `Tab` / `Shift+Tab` | 切换分组；按住 `Tab` 浮现数字角标后按 `1`–`9` 直达对应分组 |
| `Ctrl+E` / `F2` | 编辑卡片备注（支持 `#标签` 胶囊；`Enter` 保存、`Shift+Enter` 换行、`Esc` 取消） |
| `Enter` 或 `Ctrl+1`–`Ctrl+9` | 复制选中项或前九项之一 |
| 双击卡片 | 复制并尝试自动粘贴到呼出面板前的窗口 |
| `Ctrl+T` / 卡片钉图按钮 | 钉图、钉文件或钉为可编辑文字便签 |
| 卡片 ✨ 按钮 | 对文本/图片执行 AI 识别、翻译、提取、总结 |
| `Esc` | 退出搜索或收起面板 |

### 截图、滚动长图、标注与钉图
| 操作 | 快捷键 / 交互 |
| --- | --- |
| 窗口推荐 / 自由框选 | 移动鼠标高亮窗口，单击直接选中，拖动进入自由框选 |
| 实时取色 | 选区左上角实时显示 `#RRGGBB · W × H`，按 `C` 复制色值 |
| 标注工具 | `V` 移动 / `R` 矩形 / `A` 箭头 / `L` 直线 / `P` 画笔 / `H` 记号笔 / `M` 马赛克 / `T` 文字 |
| 调节粗细 / 字号 | `[` / `]`（兼容中文 `【` `】`，`Shift` 加倍步长） |
| 撤销 / 重做 / 删除标注 | `Ctrl+Z` / `Ctrl+Shift+Z` / `Delete` |
| 启动滚动长图（标注前） | `G`（穿透边框，原窗口直接滚轮滚动，`Esc` 取消） |
| 本机离线文字提取 | `O`（原图高亮抠字，支持划选、框选、双击整块、`Ctrl+A` 全选、`Ctrl+C` 复制或转便签） |
| 复制 / 另存为 / 钉到桌面 / 显隐工具条 / 取消 | `Enter` 或 `Ctrl+C` / `Ctrl+S` / `Ctrl+T` / `Tab` / `Esc` |

### 实验性能力（Windows）
- **本机 OneOCR**（「偏好设置 → 截图」）：支持一键从本机已安装的 Windows 11 截图工具提取引擎文件到运行目录 `ocr\`（零随包分发，缺文件时自动回退系统内置 WinRT OCR）。
- **图片先本地 OCR 再调 AI**（「偏好设置 → AI → 高级配置」）：图片翻译、提取、总结时优先走本机 OCR 转纯文本再调用文本模型，大幅提速并节省 Token，无文字时自动回退多模态读图。

## 数据与隐私

- 默认启用后台剪贴板记录，支持纯文本、HTML/RTF 富文本、PNG/DIB 位图、资源管理器多文件列表，并识别来源应用名称与图标。
- 已跳过常见密码管理器和隐私剪贴板格式（`ExcludeClipboardContentFromMonitorProcessing`、`Clipboard Viewer Ignore`、`CanIncludeInClipboardHistory = 0`）。
- AI 请求使用 Windows 原生 WinHTTP（支持系统代理与 TLS，禁止自动重定向），API 密钥按接口地址通过 AES-256-GCM 加密保存在本地 `credentials/` 目录。
- 可在「偏好设置 → 剪贴板 → 配置备份」中导入/导出全部配置或打开本地数据目录；支持通过环境变量 `ZHEYE_DATA_DIR` 指定独立数据目录。

## 开发与验证

在 Windows x64 上安装 Visual Studio 2022 生成工具（「使用 C++ 的桌面开发」，含 MSVC v143 与 Windows 11 SDK）与 Rust 1.97.1 MSVC（可通过 `mise.windows.toml` 安装）：

~~~powershell
mise.exe trust mise.windows.toml
mise.exe -E windows install
mise.exe -E windows run windows-test
mise.exe -E windows run windows-build
.\target\release\zheye.exe
~~~

系统剪贴板隔离集成测试（需有创建独立窗口站权限）：

~~~powershell
mise.exe -E windows exec -- cargo test --release --locked windows_clipboard_round_trip -- --ignored
~~~

## 打包分发与自动更新

- **本地一键打分发包**：运行 `powershell -ExecutionPolicy Bypass -File packaging\bundle-windows.ps1`，会自动完成单测、纯静态 CRT 构建（零 VC++ 运行库依赖、内嵌 `.ico` 图标与版本信息），并在 `target\dist\` 下生成干净的 `zheye-windows-x64.exe`、`zheye-windows-x64.zip`（不含本机 `ocr\` 目录）和 `SHA256SUMS.txt`。
- **GitHub 自动打包发版**：更新 `Cargo.toml` 的 `version` 后推送 `v*` 标签（如 `git tag v0.2.0 && git push origin v0.2.0`），`.github/workflows/release.yml` 会自动构建并发布 Windows 与 macOS 安装包及 `SHA256SUMS.txt`。
- **应用内一键更新**：「偏好设置 → 剪贴板 → 版本与更新」支持检查最新 GitHub Release、自动下载 `zheye-windows-x64.exe`、校验 `SHA-256` 哈希并原地热替换重启。
