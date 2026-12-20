# 实施任务卡 · 一次只做一张

## 每轮硬约束

工作目录 E:\Rust\AnimationAgent；参考 E:\Rust\anicraft 只读。先读 README.md（本目录）和仓库约束，查看 git status --short 与本轮文件的 git diff，记录既有变化。当前有大量未提交功能；禁止 reset、clean、stash、checkout 覆盖、提交、全仓格式化、关用户程序。仅改白名单指定区域；同名文件已有冲突、需要加依赖或超范围就停下说明。不改 Cargo、工程格式、Agent 协议、FFmpeg 参数、release 隐藏控制台设置。不得复制 HTML 到程序，不用模拟数据。以下路径除特别注明外相对 crates/app/src/desktop。不要同时给多个会话改同一文件。

每轮结束：在仓库根执行 cargo check -p animation-agent --locked、cargo test -p animation-agent --lib --locked、git diff --check；只对改动文件做格式检查。记录新文件（git diff 不显示未跟踪文件）。已有失败与本轮失败分开说明。UI 任务验证 1280×800、1120×720、系统缩放 150%，长中文、长路径、Agent 展开、拖动左右与底栏、输入框空格、空白工程。未测就写未测，不能用编译通过代替视觉验收。

可选桌面冒烟：确认 src/desktop/mod.rs 中对应 ANIMATION_AGENT_SMOKE 分支仍在后，在专用 PowerShell 会话执行。每个场景换新文件名，不覆盖旧截图；超时先报告，只处理自己启动的测试实例。

```powershell
$env:ANIMATION_AGENT_SMOKE='inspector-script' # 也可分别测试 cast、feedback、canvas
$env:ANIMATION_AGENT_CAPTURE=Join-Path $env:TEMP ('aa-'+[guid]::NewGuid().ToString()+'.png')
cargo run --locked -p animation-agent --bin animation-agent
$env:ANIMATION_AGENT_CAPTURE
```

## D01 · 主题（可直接开始）

只改 appearance.rs。定位 CHROME/SURFACE/LINE/MUTED/ACCENT 与 install；按设计稿映射，CHROME 用 #292C32，SURFACE 用 #25282E。先查常量使用点，避免把强调色当正文背景导致低对比。调整普通控件悬停、选中、焦点、禁用对比；保留字体安装、图标、欢迎插画、DPI 和已有 elegance 初始化。不改全局缩放，不在每帧 set_style。验收：菜单弹层、暗色输入框、选中标签、禁用按钮可区分。别为消灭其他文件旧色扩大范围，列残留点即可。

## D02 · 真实任务状态条（D01 后）

只改 mod.rs 中 Studio 的任务字段、job、status 底栏、相关纯展示函数及测试，以及 playback.rs 的 export、synth 调用点和 tick 中的任务收尾分支。tick 内两个 self.worker = None 位置都要同步清理任务元数据，在任何可能提前返回的 ? 之前完成；Empty 不清理。work 里 busy 还包含导入对话框和聊天，不能拿 busy 当作 worker 正在运行的依据；仅打开导入对话框不显示后台进度。import.rs 和 sharing.rs 的调用走原 job 通用入口，不改这两个文件。先搜全部 self.job、worker.take、progress.store。当前 job 共用 AtomicU32，只有 engine/media.rs 的视频导出写真实帧百分比；TTS 不能显示 0%。保持原 job 签名作为通用入口，增加内部分类入口，记录 Generic / Speech / Export 和开始时间；实际启动任务时设置，所有成功、失败、断连路径清空。取消文件对话框不得产生任务。不要重置正在运行的任务。

提取纯展示计算（传入 elapsed、kind、progress、busy）。不足 180 ms 不显示进度控件；未知时转圈+任务名；Export 0..99 用 egui ProgressBar，宽度不超过剩余空间且上限 160；100 仍 busy 显示“等待编码完成”，只在 Finished::Video 成功后显示完成。保留聊天状态、错误全文 hover、fps/图层；过窄先隐藏次要统计再缩条为百分比。底栏本轮保持原 28 高，禁止内容撑宽或改变面板 ID。不要新增持续重绘循环。单测 179/180 ms、未知任务、0/99/100、失败后 idle、下一任务无残留。禁止改编码器、异步模型和关闭保护。

## D03 · 工作区预设数据（独立纯逻辑）

只新增 workspace_layout.rs 和 mod.rs 一行模块声明，不改 Studio。定义 WorkspaceKind、PanelId、DockSide、TabGroup、WorkspaceLayout，稳定英文 ID，不存 UI 对象或工程数据。按 README 五行表构造默认值；中心和底部用独立模式枚举，顶部工具栏与工具列不是普通可关闭标签。纯函数 normalize：重复面板保留首次、删空组、活动标签无效回首项、非有限/负尺寸回默认；允许用户关闭所有可选面板。提供 reset 当前布局，不读写磁盘。用现有 serde（确认可用再用），未知面板可忽略而不是整份反序列化失败。单测五套预设、重复、未知、无效 active、尺寸异常、重置隔离、正常往返。此卡不接 UI，明确报告暂未接线，不全局 suppress warnings。

## D04 · 播放器细节（D01 后）

只改 transport.rs 的 player_tools 和其私有绘制辅助。复用已有 icon、seek_frame、时间码；核对现有按钮清单，命令不增删。紧凑时优先保留上一帧、播放/暂停、下一帧和时间码，其余移入更多菜单；宽布局居中播放组，左右端信息不挤压中间。按当前可用宽度决定模式，不用上帧内容宽度。所有图标悬停提示，禁用态不能触发。保留时间单位和原快捷键。测试已有 transport_steps_by_frames_and_clamps_to_scene，人工拖动侧栏跨断点，无一帧内反复换行或闪烁。

## D05 · 启动状态视图（需主程先确认接口）

只新增 startup_view.rs、mod.rs 模块声明。**没有主程提供的启动状态类型和绘制调用签名就停止，不自行构建另一套状态机。** 输入为只读阶段、真实计数、耗时、可用动作；输出重试/返回/复制意图。复用 D01 配色；无总数或总数 0 不做除法，长错误可滚动复制。不自己开线程、读工程、模拟进度、改 start 或拦截关闭。测试短任务无弹层、失败可返回、旧错误不残留。

## 主程保留任务（不派给 DeepSeek）

1. D02 后重构启动。当前 start 在 run_native 前调用 app.open/chat.init，单画进度条无效。先测首帧；保留 smoke 特殊初始化。将启动路径作为待处理请求，首帧后调度。拆分 Studio::open 的保存旧工程、aapack 合并/提取对话框、Document::open_desktop、提交及缓存失效；UI 决策留主线程。审计 Send 与副作用，仅把安全的读取/解析放后台；带代次回传，失败不覆盖旧文档，防重复保存和重复 init。定义 D05 接口后再派发。测空启动、带路径、损坏路径、取消包导入、读时关闭、重试、命令面板及截图冒烟。
2. D03 评审后接入 Dock。先把现有 left/right 索引映射稳定 ID，保留 bounded_panel_content、PanelState 上限与自动保存；一帧每面板最多画一次。先保存/恢复及重置，再拖动停靠与浮窗。验证切换不丢编辑、Agent 不撑宽、屏幕变更可恢复。
3. 独立分支验证 AniCraft 适配、实际增量测量、样本回归及授权边界。通过后再接多文档、局部时间轴和命令事务。每一步保留旧读取路径作对照，不以演示图替代实际解析。
