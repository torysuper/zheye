# 折页 Windows 剪贴板预览版

此分支面向 Windows x64，沿用 egui 历史面板和本地 SQLite 存储。截图、桌面钉图、AI 和配置导入导出尚未开放。

## 使用

运行 `Zheye.exe` 后，从其他应用复制文本、图片或文件。按 **Alt+Shift+V** 呼出面板，也可以单击托盘图标。右键托盘图标可打开偏好设置或退出。

| 操作 | 效果 |
| --- | --- |
| 输入关键词或 Ctrl+F | 搜索历史 |
| 左右方向键 | 选择卡片 |
| Enter 或 Ctrl+1 至 Ctrl+9 | 复制选中项或前九项之一 |
| 双击卡片 | 复制并尝试粘贴到呼出面板前的窗口 |
| Esc | 退出搜索或收起面板 |

双击粘贴适合从目标输入框用快捷键唤出面板。若焦点已改变、目标以管理员身份运行，或应用不接受 Ctrl+V，请在目标窗口手动粘贴。文件仅保存路径，原文件移动或删除后无法恢复。剪切文件取回时按复制处理。

偏好设置可以暂停记录、更改快捷键、设置保留期限和开启登录启动。登录启动默认关闭，开启后使用当前用户的 Run 项传入 --background。移动可执行文件前请先关闭此选项。

## 数据与限制

默认启用后台记录，每 260 毫秒检查剪贴板序号。快速连续复制可能只记录最后一次。支持 Unicode 纯文本、PNG、DIB 位图和资源管理器多文件列表。每条上限 64 MiB，默认保留 100 条普通历史、30 天。未保留富文本样式和来源图标。

历史保存在本机用户目录，未加密。已跳过声明禁止历史记录的常见剪贴板格式，但有些程序复制密码时只写普通文本。处理敏感内容前可在偏好设置中暂停记录。设置环境变量 ZHEYE_DATA_DIR 可指定独立的测试数据目录。

## 开发与验证

在 Windows x64 上安装 mise 和 Visual Studio 2022 生成工具。选择「使用 C++ 的桌面开发」，保留 MSVC v143 x64/x86 生成工具和 Windows 11 SDK。安装目录可以自定义。Windows 配置通过 mise 固定 Rust 1.97.1 MSVC，使用 Cargo.lock 构建，保留原有的 mise.toml。请从仓库根目录运行以下 PowerShell 命令。

~~~powershell
mise.exe trust mise.windows.toml
mise.exe -E windows install
mise.exe -E windows run windows-test
mise.exe -E windows run windows-build
.\target\release\zheye.exe
~~~

本地也可以将 mise.windows.toml 复制为 Git 忽略的 mise.local.toml，此时命令可以省略 -E windows。已有本地配置时请合并，避免覆盖。

自动测试覆盖路径与中文数据持久化、透明位图转换和隐私标记。另有一项系统剪贴板集成测试，需要能创建独立窗口站的账户。它在子进程的私有剪贴板中运行，默认跳过。

~~~powershell
mise.exe -E windows exec -- cargo test --release --locked windows_clipboard_round_trip -- --ignored
~~~

实机验收时，可用记事本、画图和资源管理器分别复制中文多行文本、图片和多个文件，确认历史预览并从目标窗口唤出面板双击粘贴。还应检查暂停期间不记录、重启后保留历史、快捷键冲突提示以及登录后仅显示托盘图标。
