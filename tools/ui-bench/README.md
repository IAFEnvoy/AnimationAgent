# AnimationAgent UI 选型基准 v1 · DS 执行单

目标是提供可复跑证据，不是改造产品。仅在本目录工作，不改上级 Cargo.toml、Cargo.lock、target、产品代码、SP05、TODO 或全局设置。不要 git add/commit。无需付费服务、真实工程或用户数据。禁止以模拟数字充当结果。

## 1. 身份与隔离

- Rust 2024、Windows x64。先通过上游官方仓库/manifest 确认版本、license、后端、Windows 支持。egui 基准用 eframe 0.38.1，A 为 WGPU（Windows FIFO，记实际 API/显卡），B 为 Glow，分别对应主编辑器和独立工作台。C 是 DEEIX-AI/cpui，D 是用户指名的 nsh，必须确认具体 UI 项目。crates.io 同名 nsh 是 shell，禁止拿 shell 做对比或擅换 GPUI。没明确链接则 D 标待确认，先做 A/B/C。若特定后端无法运行，保留真实编译日志、版本和复现命令，不用替代品冒充。
- 本目录是自含 [workspace]；先 `cargo test --offline --release --locked`，`cargo run --offline --release --locked` 对照 fixture.txt。此命令只校验数据，不是性能结果。不要修改冻结的 src/、PNG、fixture.txt、采样器与根清单。各实现放 adapters/<id>/，各自 Cargo.toml 自带 [workspace] 和 aa-ui-bench={path="../.."}，独立 Cargo.lock。不得依赖 aa_core、生产 DLL、Python UI 或网页套壳。共用实验逻辑可放 adapters/common。其它脚本和报告写 results/。专用 CARGO_TARGET_DIR 放本目录 target/<id>，不改全局环境。只构建 Release，保持优化级别、LTO、字体、DPI、窗口尺寸、主题、内容、限帧一致。禁止同时链接多个 UI 后端来测单个包体。记录每个适配器新增依赖/自写控件及实现成本。
- 只读对照 E:/Rust/AnimationAgent/crates/app/src/desktop/{appearance,workspace_layout,timeline_panel,waveform,chat}.rs、render/preview、crates/screenplay/src/app/{shell,agent}.rs。数据集是独立缩减工作负载，不包含真实生产渲染器。theme.rs 为工作区尺寸及配色快照，LANES / GUTTER 是简化的时间轴坐标；两个品牌 PNG 来自项目，非外部下载。大数据为固定种子合成，禁止读用户聊天、素材库、模型配置。

## 2. 一样的画面、一样的工作量

每个前端各自使用原生控件、布局、字体和事件，不允许把整个 UI 烘成一张图。必须真正实现点击、文本编辑、滚动和分隔条拖动；不支持则明示。基准客户端 1360×850 逻辑点，记录实际物理像素和系统缩放，字体同一款本机中文字体 13 逻辑点。大窗口和窄窗口另测 1920×1080、1000×640，禁止悄悄用不同分辨率比较。保留同时间点截图核对可见项和文字。

- 主编辑器：菜单及工作区、文件标签、左侧工具列和对象树、中央 16:9 画面/播放栏、右侧属性/Agent、底部时间轴、状态栏。用 theme 常量，左树行高 24，选中行高亮，缩略图使用 MASCOT，长名截断并有提示。时间轴画可见的全部 5 轨：每片段一个台词块、一个动作条、64 个峰值、4 个口型点和一段字幕；固定刻度、播放头。可裁剪/虚拟化，记录策略及实际画出的条目数，不能删数据。深色背景，画面用一份缓存的 frame(0)，等比缩放；基础负载不读盘、不执行解码或推理。
- 工作台：左侧实际可编辑的长中文剧本、右侧 Agent 多行气泡、输入框、发送/停止和 SCRIPT 图标；可调整左右比例。使用 Fixture.paragraphs.join("\n") 和 messages；不许截图模拟输入框。单独说明长文本控件和自绘/原生输入法路径。
- `Fixture::new(false)` 为普通，true 为 10 倍重载；一次生成，只在相关场景保留对应数据；blank 不构造数据。动态测试按单调时钟 `trace(case, elapsed_ms, duration)`，掉帧跳到当前时间，不按渲染次数推进。预热后时钟归零。采集时机独立于重绘，禁止为 idle 加定时刷新。鼠标重放与真实 OS 事件分开记录。

| case | 必做工作 |
|---|---|
| blank | 仅窗口，空闲不请求刷新，单独计框架底噪 |
| idle | 完整编辑器静止，画面上传一次；另做最小化/恢复和遮挡 |
| hover | cursor 按窗口宽高比例扫过控件，触发真实命中测试和悬停态，不能只画假光标 |
| resize | docks 分别作为左宽、右宽、下高，连续重排；另测实际窗口拖边 |
| tree | scroll 映射整个对象树可滚动距离，持续选中视口中间行并更新属性 |
| scrub | 总可见时间 = duration/zoom，以 play_ms 为中心夹紧边界；visible 取交集，更新播放头、字幕、波形和预览 |
| play | 25 fps 更新 play_ms、字幕、播放头，显示 12 秒窗口，以 12 秒为页；预上传四个 frame，按 frame 索引换纹理 |
| upload | 同 play，但只持有一张 GPU 舞台纹理，每次索引变化上传整帧 1920×1080 RGBA8，CPU 路径等量刷新；四块源数据在计时前生成，不允许模拟零拷贝 |
| chat | 工作台历史到底，最后一条每 50ms 追加一个 Unicode 字符，循环“场景一：你好，AnimationAgent！继续检查台词和动作。 ”，依据 token_count 补齐并跟随滚动；不联网 |
| script | 工作台长文档按 scroll 滚动、光标定位；另测中文输入、撤销、选择、粘贴万字 |

## 3. 测量协议

1. 先冒烟每个适配器并核对截图，再串行采样。记录 Windows、rustc、驱动、GPU/CPU/RAM、DPI、刷新率、显示器、电源模式、提交/依赖版本、实际 vsync、渲染 API、日志开关。不得关闭用户应用、修改系统设置或安装驱动。检测同机编译与高负载；若 SP05 正在编译，先开发，正式测量等机器空闲，受污染的轮次保留并重跑。前台、无遮挡、同位置，轮换框架次序。无无干扰条件就注明限制。
2. 冷启动（明确仅首次启动，不清系统缓存）、热启动各记进程启动到首帧提交和首次可交互，热启动至少 5 次。每项预热 5 秒、正式 30 秒、至少 3 轮。普通跑全量；重载至少 tree/scrub/chat/script。hover/resize/tree/scrub/script 目标 60Hz，play/upload 25Hz，chat 20Hz，idle 按需；统一记录预计/已消费更新数、丢失或合并次数。额外测 10 分钟循环以及反复切页、缩放、开关弹层后的资源回落。机器或预算不足时优先完成普通场景，明确未跑项。
3. 提供一键 PowerShell 运行脚本，每个适配器支持 `--case --stress --warmup --seconds --out`，自动退出，只清理由测试启动的实例。每轮独立目录。用 `pwsh -File sample.ps1 -ProcessId <PID> -Seconds 30 -OutFile <resources.csv>` 或等价工具，按就绪信号同步；采样脚本只测单进程，子进程需另计。CPU 单位为平均占用逻辑核心数，不等同整机百分比；WS 和 Private Bytes 分开。另测 GPU 引擎占用、专用/共享显存、句柄、线程、EXE 及运行必需依赖大小、增量编译时间。GPU 数据必须按 PID 归属，不可拿整机冒充；采不到写 N/A。
4. 适配器以缓冲方式记录每次真正提交的 CSV，列 `submit_ms,ui_ms,input_to_submit_ms`，时间均为单调毫秒；未知留空，不能用 UI 回调冒充 present。`python summarize.py resources.csv frames.csv` 单轮统计，若拿不到提交时间则只传 resources.csv，回调时间单列。汇总各轮中位数与范围，保留原始日志、长帧时间线、最差帧。分别列 UI 自身耗时和帧间隔 p50/p95/p99/max，超 20/33.33/50/100ms 数；按各自目标帧周期另算超过 1.5 倍周期的比例和漏更新数，不能把正常 40ms 播放或闲置判为卡顿。可用 PresentMon 等已有工具交叉验证；输入事件到提交不等于输入到屏幕。禁止用平均 FPS 替代卡顿验证。抓图和录屏另跑，不混入计时轮次。
5. 人工/真实系统事件验收：中文 IME 组合与候选框定位、空格不误触播放、剪贴板、焦点/快捷键、滚轮、连续拖拽、上下左右面板最小尺寸、Agent 展开不撑宽、长路径、菜单弹层、跨屏 DPI、鼠标移动闪屏、最小化恢复。标清真测/程序回放/静态推断/未测。闪烁不能仅凭单帧截图判通过。
6. 适配性另做专项：现有 WGPU 30 舞台的纹理共享/跨设备拷贝，是否需 CPU 回读、中文字体、停靠、无障碍、窗口、主题、许可证、维护、Windows 支持、二进制和迁移成本。分清已跑通 PoC 与仅阅读源码；能做则单独做 GPU 离屏纹理接入实验，不能把 CPU upload 当作生产零拷贝。主编辑器和工作台分别推荐，必须包含保留现状及局部优化选项，不凭空打分。

## 4. 交付

在 results/REPORT.md 给出摘要、每组实测表、缺失能力、复现命令、截图索引、异常与置信度、分端建议。交付 adapters/ 源码和锁文件、运行/汇总脚本、原始 CSV、环境清单、实际截图、错误日志。不得改变产品或提交 Git。向用户报告实际完成和阻塞项。
