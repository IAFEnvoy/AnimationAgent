# C01–C04 启动流程与 D05 交接

正常桌面启动从首次 UI 回调发起配置读取。工作线程构建 Chat、检查包、解包或读取 Document，主线程按帧检查完成状态，处理目录和基准文件选择，提交完整文档和 GPU 界面。关闭时等待当前任务结束再关闭窗口。没有并发替换任务。读取失败可重试，解包成功后重试直接读取已解出的文件。取消选择返回欢迎页。工程内再次打开文件沿用原有流程。旧 smoke 用例保留同步准备，新增 startup 模式走正式异步流程。

## D05 可直接复制的任务

```text
执行 D05。项目 E:\Rust\AnimationAgent。只允许修改已有 crates/app/src/desktop/startup_view.rs。先阅读 docs/animate-design/README.md、TASKS.md 的通用约束、desktop/startup.rs、startup_view.rs、appearance.rs。已有视图已经接入，不新建模块，不改 mod.rs、启动逻辑、Cargo、图标库和工作区。保留其他人的修改，不进行 Git 覆盖操作。
保留 pub(super) fn show(ui: &mut Ui, state: State<'_>) -> Action 签名。沿用 CentralPanel，设计简洁居中的深灰蓝色启动画面，使用现有主题和中文字体，避免整屏大卡片。state.closing 优先，显示正在等待后台结束，禁止操作。state.error 为 Some 时立即显示失败原因，支持长路径换行、滚动和三个按钮，分别返回 Action::Retry、Welcome、Copy，默认 Action::None。不要直接开线程、读文件、复制剪贴板、操作工程、管理窗口或添加全局重绘。正常阶段为 Configuration、InspectPack、Unpack、Open。elapsed 是当前阶段耗时，180ms 内只显示稳定的品牌区域，之后显示真实阶段和不定进度指示器，超过 10 秒显示耗时。无总量字段，禁止模拟百分比、固定延迟、虚构工作区加载。不要让错误文案撑开布局。用 egui 离屏测试覆盖关闭、失败长文本和短任务。只格式化 startup_view.rs。运行 cargo check -p animation-agent --locked 和 cargo test -p animation-agent --lib --locked -- --test-threads=1。基线 143 通过、3 忽略。需要截图时先构建匹配的 aa_editor 和 animation-agent，按本文的 startup 冒烟方法测试临时损坏工程。汇报真实截图、测试和未测项，完成 D05 后停止。
```

## 复现与计时

在独立 PowerShell 会话中运行。正常使用不设置环境变量。未指定日志时不写计时文件。

```powershell
cargo build --release --locked -p aa_editor -p animation-agent
$dir = New-Item -ItemType Directory -Path (Join-Path $env:TEMP ([guid]::NewGuid().ToString()))
$env:ANIMATION_AGENT_STARTUP_LOG = Join-Path $dir.FullName 'startup.txt'
$env:ANIMATION_AGENT_SMOKE = 'startup'
$env:ANIMATION_AGENT_CAPTURE = Join-Path $dir.FullName 'failed.png'
$bad = Join-Path $dir.FullName 'bad.aaproj'
Set-Content -LiteralPath $bad -Value 'bad'
Start-Process target/release/animation-agent.exe -ArgumentList ('desktop "' + $bad + '"') -Wait -WindowStyle Hidden
```

按 PID 分组，unix_us 为墙钟时间，desktop_us 为进入桌面模块后的单调时钟。main 为 EXE 入口，window_created 为创建回调，first_ui 为首次 UI 回调，interactive 为正常 work 首次成功返回，preview_ready 为舞台首次可提交有效纹理。均不代表显示器实际呈现时刻。document_start 到 document_loaded 含线程调度和 UI 轮询。首次预览可能在 interactive 前记录。未记录文件名或对话内容。

本机 Release 连续热启动各五次，从 main 起算中位数（最慢），单位 ms。欢迎页窗口 339.8（387.4），首次 UI 348.0（397.3），可操作 447.3（500.5）。新建空工程窗口 337.3（360.3），首次 UI 343.7（366.7），可操作及预览 488.8（629.2）。工程读取阶段 25.2（27.4）。没有改动前对照，不能推断加速幅度。
