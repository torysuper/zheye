# 折页 macOS 原生交互验收

当前安装包为 [折页.app](target/macos/折页.app)。以下记录针对 2026 年 12 月 22 日的本地构建，使用隔离数据目录和测试窗口。旧版偏好设置的三标签对照保留在本文末尾。

## 入口与标注

| 复核项 | 本次结果 |
| --- | --- |
| 1、2 统一操作条和就地编辑 | [截图](target/design-qa/interaction/capture.png)与[钉图](target/design-qa/interaction/pin.png)使用相同的 16 个图标位置。钉图中图钉亮起，滚动按钮禁用。直接在图上标注和撤销。 |
| 2 文件 | 测试验证图标、无额外工具条、拖动和关闭。双击交给 NSWorkspace 打开，未在用户的默认应用中逐类打开文件。 |
| 3 数字配置 | [剪贴板偏好](target/design-qa/interaction/settings0.png)提供减号、直接输入、加号和常用值列表。自动测试覆盖加减、连续键入数字和按回车提交。 |
| 4 滚动截图 | 用真实 ScreenCaptureKit 采集合成滚动窗口，选区 848 × 640，预览延长至 1180 行后随回滚缩短。Rust 测试另覆盖回到原点、缓存复用、固定页眉页脚及失配时保留已拼接内容。尚未逐个验证动态网页、视频、游戏和所有浏览器。 |
| 5 唤起 | 见下方计时。无需先对整屏进行 PNG 编解码。 |
| 6 文字便签和 AI | [工具条](target/design-qa/interaction/note.png)支持另存为新历史、复制和关闭。自动测试核对编辑后回调携带新内容，原始文本不变。[模型与接口](target/design-qa/interaction/ai-models.png)和[高级配置](target/design-qa/interaction/ai-prompts.png)均已核对。详见下方 AI 验证。 |
| 7、12 来源与对齐 | [历史面板](target/design-qa/interaction/history.png)用合成记录核对搜索、分类、添加按钮居中，备忘录、终端和访达显示系统应用图标。无匹配时使用通用图标，来源信息留在悬停说明。 |
| 8 需求范围 | [设计文档](docs/design.md)列出已确定交互。跨应用拖放与输入法自动切换仍为后续工作。本轮仅验收 macOS。 |
| 9 两种钉图位置 | [截图直接钉住](target/design-qa/interaction/direct.png)的窗口与原选区逐点相等，仅短暂亮边。历史钉图测试核对右上角、宽度限制和连续两张不重叠。未逐个验证异构多屏、桌面空间切换及屏幕被钉图占满的情况。直接钉滚动长图对齐取景区右边，按可用高度适配。 |
| 10、11 标注对象 | 确认矩形拖边移动和拖角缩放、线段端点调整、中文文本、撤销重做、记号笔、[涂抹马赛克](target/design-qa/interaction/mosaic.png)以及缩放后[原像素输出](target/design-qa/interaction/result.png)。参考 [Snipaste 的标注和贴图交互](https://github.com/Snipaste/feedback/wiki/Getting-Started)，保留本项目的 V 选择和原位编辑。 |

## 窗口推荐与模型菜单

- [菜单栏图标](target/design-qa/interaction/menu-icon.png)使用取景框和四角星。合成窗口测试覆盖前台优先、重叠层级、自身排除、边缘裁剪、移到空白处、单击确认、两倍像素换算和自由拖动。没有逐台验证外接显示器。
- [收起](target/design-qa/interaction/catalog-0.png)与[展开](target/design-qa/interaction/catalog-1.png)使用临时数据目录和本机测试服务。打开设置未发送请求，展开后获取一次。另测两种分页、无权限、拒绝重定向、切换供应商、输入过滤和回车选中。所列模型为合成数据。

## AI 验证

- [MiniMax 接口](target/design-qa/interaction/ai-minimax.png)、[M3 思考开关](target/design-qa/interaction/ai-toggle.png)、[M4 思考深度](target/design-qa/interaction/ai-depth.png)、[自定义采样](target/design-qa/interaction/ai-custom.png)和[用量记录](target/design-qa/interaction/ai-usage.png)均以隔离配置核对，截图中的数据为合成样例。
- [本机模拟接口](target/design-qa/interaction/ai-generation.log)覆盖 15 次请求，核对文本和图片模型、认证头、两种协议、输出限制和用量。图片用没有文字的合成图案，核对读图请求中的像素尺寸。最后一条故意触发输出上限。
- 从截图工具条选择翻译，核对[叠加结果](target/design-qa/interaction/translated.png)和[对照工具条](target/design-qa/interaction/translation-bar.png)，切换原文与译文，再打开并关闭文字便签，随后选择总结。确认两次都发送带标注的 340 × 150 选区，截图及工具条保留，结果与选区和工具条不重叠。退出截图后结果继续显示。另检查文字输入框关闭背景绘制且背景色透明。
- [密钥保存状态](target/design-qa/interaction/ai-saved.png)与[重启验证](target/design-qa/interaction/ai-restart.log)使用独立数据目录。用虚构密钥配置应用，重启后完成四个图片任务和一个文本任务，临时应用数据文件中未检出该密钥明文。单元测试覆盖不同地址隔离、篡改检测、清除和权限。没有读取用户钥匙串，也没有测试真实供应商的响应速度。

## 截图首帧

以下为加入窗口推荐前的历史基线。

在已有屏幕录制权限的 Mac 上，用独立原生测试进程创建合成滚动窗口。计时从调用原生截图入口到测试窗口完成 display 调用，不包含全局快捷键分发、首次系统授权或显示器扫描输出。每行按连续 6 次请求列出毫秒值。这是本机观测，不能据此承诺所有设备的上限。

| 测量 | 首次 | 第二次 | 第三次 | 第四次 | 第五次 | 第六次 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [首次框选优化前的一轮](target/design-qa/interaction/final.log) | 666.3 | 542.4 | 69.4 | 74.5 | 72.0 | 83.2 |
| [延迟分配画布](target/design-qa/interaction/layers.log) | 219.8 | 130.4 | 82.5 | 75.0 | 82.1 | 75.3 |
| [复测](target/design-qa/interaction/recheck.log) | 199.5 | 126.5 | 71.3 | 76.5 | 77.3 | 76.7 |

## 回归与打包

- 10 个 Rust 测试通过，另运行 `mise exec -- sh tests/native.sh` 验证 AppKit 窗口、首次鼠标事件、工具条与输出。
- 格式检查、严格 Clippy、Release 构建、签名及 Info.plist 检查通过。签名包使用空白目录启动，初始历史 0 条，保留 100 条或 30 天，默认 PNG，截图入库关闭。
- 测试图和日志位于本机 target 目录，清理构建产物后会移除。窗口截图、模型模拟和首帧性能分别验证，未将全部流程串为一个自动化用例。

## 上一轮偏好设置视觉对照

第 1 张设计稿为 [视觉参考](/Users/tory/.codex/generated_images/01a29c51-b2a9-7541-b7b3-63eced4d6906/exec-ea1ab6ae-3734-4df0-bcda-bd53fd81bb13.png)。[原生截图](/Users/tory/Private/code/zheye/target/design-qa/preferences.png)使用 740 × 530 pt 的 macOS 窗口，默认导出目录未指定，格式为 PNG，截图历史关闭。原稿是 1482 × 1061 px，实装为 1480 × 1060 px。两张图等比缩至 740 × 530 px，用于[整窗对照](/Users/tory/Private/code/zheye/target/design-qa/comparison.png)和[控件区域对照](/Users/tory/Private/code/zheye/target/design-qa/controls.png)。

### 对照过程

- 首轮观察到顶部标签组偏左、导出目录值居中、下拉边线较弱，快捷键面板末行需要滚动。复拍确认标签居中、目录值左对齐、下拉和选择按钮边线可见，[快捷键](/Users/tory/Private/code/zheye/target/design-qa/shortcuts.png)五行可同屏阅读。
- 顶部标题、标签、表单标签与辅助文字的层级清晰。实装采用 macOS 可用字体，标题和标签字重略轻，窗口控制按钮颜色由 macOS 根据焦点设置。
- 标题区、标签、表单的边界和双列控制轴与参考一致。颜色沿用雾白底、细灰线、青灰选中底和深灰蓝强调色。导出下拉保留原生控件行为，默认底色略深。
- 顶部图标和交互控件按 Retina 清晰呈现。截图设置的三项标签与辅助文字与参考一致。[截图工具条](/Users/tory/Private/code/zheye/target/design-qa/capture-toolbar.png)和[剪贴板历史](/Users/tory/Private/code/zheye/target/design-qa/history.png)用合成画面和测试记录核对了共用配色。
- 9 项回归测试通过，包括导出偏好持久化、PNG／JPEG 显式导出、截图选区与标注、剪贴板与分组。视觉验证使用原生测试窗口，构建产物通过本地签名校验。

