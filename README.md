# AnimationAgent

Windows 原生桌面动画编辑器。参考 [FunnyAnimationAssitant](https://github.com/wormsun/FunnyAnimationAssitant) 的编辑流程和 .anime 2.x 数据格式。原创代码采用 [AGPL-3.0-only](LICENSE)，第三方来源见 [NOTICE](NOTICE)。

[文档索引](docs/README.md) · [待办与验收](docs/TODO.md) · [素材导入](docs/imports.md)

## 启动

标准构建使用 Rust 1.95 与 Windows x64 MSVC。桌面端基于 egui、wgpu 和 WGSL；主题、欢迎页卡片和侧栏标签由 `egui-elegance` 提供。发布构建使用 `cargo build --workspace --release --locked`，生成 [Release 编辑器](target/release/animation-agent.exe)、[剧本工作台](target/release/screenplay.exe)、CPU 推理程序 `infer.exe` 和五个应用 DLL。手工部署请参阅[模块清单](docs/modules.md)。视频导出优先使用程序同目录下的 `tools/ffmpeg.exe`，再查找 PATH。

- [特效插件使用与开发](docs/effects/README.md) · 支持单节点预览、分组、64 节点渲染图、嵌套引用与联动更新、跨工程对象匹配与重新绑定、独立插件导出、后台预热与磁盘检查点、跨帧反馈、独立分辨率、场景对象输入、多纹理渲染图、有界循环、多遍滤镜、网格形变和时间轴变换。17 个随程序提供的插件覆盖原有 11 种效果，另附「旧照片」与「匀速旋转」安装示例。
- [NSIS 安装包与验证](packaging/windows/README.md) · 运行 `pwsh -NoProfile -File packaging/windows/build.ps1` 一次生成完整包和无内置 FFmpeg 包，产物位于 `target/dist`。
- [FFmpeg 分析与定制设计稿](docs/ffmpeg-design.md) · 完整版内置定制 FFmpeg，导出 MP4 时自动试用 NVENC、QSV、AMF，无法使用时回退 CPU。命令行可在分集编号后指定 `auto`、`nvenc`、`qsv`、`amf` 或 `cpu`。

~~~powershell
cargo build --workspace --release --locked
cargo run --release --locked -- examples/stage.aaproj
cargo test --workspace --locked
cargo run --release --locked -- export examples/stage.aaproj output.mp4 1
~~~

导出 MP4 时，画质档位按分辨率和帧率设置目标视频码率，拖动或点击码率数值可切换为自定义。编码速度控制压缩耗时与画质的取舍，不改变播放速度。预计大小按本集时长和音视频目标码率计算，静态画面较多时实际文件可能小得多。显卡检测使用标准档试编码，自动模式失败后保留所选参数改用 CPU。

命令行示例：`animation-agent.exe export 项目.aaproj 成片.mp4 1 auto 6000 fast 192`。分集编号之后的参数按顺序可省略：编码器（默认 `auto`）、画质（`compact` / `standard`（默认）/ `high` / `ultra` 或 100–160000 kbps 的整数）、速度（`fast` / `balanced`（默认）/ `slow`）、AAC 码率（96 / 128 / 192（默认）/ 256 / 320 kbps）。

导出预设默认跟随工程。也可在上例中用下列 ID 替换 `6000`，例如 `animation-agent.exe export 项目.aaproj 竖屏.mp4 1 auto douyin`。预设仅改变成片尺寸、输出采样帧率和音视频编码参数，不改工程；画幅不同时默认等比居中补黑边，桌面端可预览并选择居中裁切或模糊背景。放大不会增加原始素材细节。

- 专业：`prores422hq`（MOV，ProRes 422 HQ）、`h265_10bit`（MP4，HEVC Main 10），均为 CPU 编码。桌面端支持命名保存预设、混合格式批量队列，详见 [导出工作流](docs/ffmpeg-design.md)。
- 通用：`480p`、`720p`、`1080p`（CQ26）。
- 恒定质量：`master_cq18`、`web_cq26`、`web_cq30`。分别用于母版、社媒、审片。不同编码器的质量控制方式不同，数值不保证相同画质，文件大小不做固定码率估算。
- 横屏：`bilibili`、`bilibili_60`、`bilibili_4k`、`youtube`、`youtube_4k`。
- 竖屏：`tiktok`（抖音/快手 4 Mbps）、`douyin`（抖音/TikTok 5 Mbps）、`weibo`、`wechat_channels`、`xiaohongshu`。

直接运行 [桌面编辑器](target/release/animation-agent.exe)，点击「试用可编辑示例」可操作 [月亮也加班](examples/stage.aaproj) 的临时副本。要长期保留临时示例及素材，请选「文件 → 打包与分享 → 完整打包」。直接打开已有的原生工程会自动保存到该文件。构建、运行均不需要上游仓库。

顶部菜单按文件、编辑、视图、插入、修改、命令、控制、窗口、帮助分组。「文件」下可导入素材、导出 MP4 / MOV 或批量输出 或当前帧 PNG、打包与分享工程。「命令」下可搜索命令、打开动画助手或管理特效插件。「窗口」下可切换工作区或找回面板。未保存时工程名带星号。

- 「编辑」的复制、剪切、再制和删除针对当前对象。工程内剪贴板支持跨场景粘贴（Ctrl+V）、原位粘贴（Ctrl+Shift+V），关闭或切换工程时清空。组合可整组复制；删除或剪切前需解组，有对白的角色需先更换说话人。
- 「修改」可旋转、翻转、重置变换、解除父级，Ctrl+↑/↓ 在同级移动，按住 Shift 置顶或置底。对象栏的勾选集合用于编组和对齐，Ctrl+A 勾选所有顶层对象，Ctrl+Shift+A 取消勾选。
- 「视图」的 100% 以适配画布为基准。「控制」可跳转本集场景和剧本片段起点、设置预览音量与倍速。「文件」的最近记录只在本次运行期间保留。

## 工程与分享

**日常编辑用 .aaproj，发给别人用 .aapack。** 新建、另存和自动保存默认写入 .aaproj。桌面打开 FAA工程文件（.anime）后，首次保存会创建同目录的原生工程，原文件保留。旧版 JSON 容器已停用，仓库内三个示例已转换，均引用旁边的 [chimes.wav](examples/chimes.wav)。

### .aaproj 版本 2

工程是 ZIP，内部只有 UTF-8 XML 文档。主文件 `project.xml` 保存项目设置、素材库、分集和有序场景 ID。`scenes/<场景 ID 的 SHA-256>.xml` 分别保存场景布景、动作和剧本。`references.xml` 记录每个文件的路径、字节数和 SHA-256。XML 显式标记字段、数组、数字、字符串等类型，以保留 .anime 的未知扩展字段。

- 导入图片和录音时直接引用原件。路径优先相对工程目录计算，跨盘或向上超过三级时使用绝对路径。另存会重新计算相对路径，素材留在原位。移动工程时请一并保留引用关系。
- 打开时并行核对素材。缺失、不可读或内容改变时顶部显示警告。自动保存保留已有指纹。确认替换无误后选「文件 → 打包与分享 → 核对并更新素材指纹」。缺失文件需要先恢复或修正引用。
- 不同场景可独立编辑，提交时合并其他场景的更改，同一场景冲突会拒绝覆盖。场景分批并行编码，复用未变化的 ZIP 压缩条目。写入由旁边的 .aaproj.lock 串行保护，最终原子替换整个容器。此机制用于本机共享文件，跨机器协作请使用分享包。
- XML 总量上限 128 MiB。命令行直接对 .anime 运行 Agent 或 MCP 会修改传入的原文件。

### .aapack 完整分享与差量同步

1. 分工前保留一份双方共同的 .aaproj 快照。首次传递项目用「文件 → 打包与分享 → 完整打包」。之后使用「差量打包」时，选择双方开始编辑前的快照。**基准选错会导致误判。** 每轮协作完成并同步后，保留最新的共同版本作为下一轮基准。
2. 后台校验素材并预估体积。包中包含可移植的 `project.aaproj` 和 `media/<SHA-256>`。差量包另含 `ancestor.xml`，记录基准的结构、顺序与内容摘要。基准已有的素材不重复发送，素材按文件增量同步。
3. 接收方打开本地工程，用「文件 → 打包与分享 → 合并差量包到当前工程」选择 .aapack，也可以直接拖入新版差量包并选择合并。旧包没有摘要时，请从菜单导入，并手动选择共同基准。仍可选择解包为独立工程。
4. 合并先保存本地编辑，再按 ID 比较共同基准、本地与传入版本。单方修改、新增、无争议删除和双方相同的修改会自动合并。同一场景双方修改不同，或一边删除另一边修改时，逐项选择「是」保留本地、「否」采用传入、「取消」放弃整次合并。共享素材库条目按 ID 单独处理，选择会影响所有引用它的场景。同一场景内不自动拼接剧本段。
5. 本地已有的素材会校验后复用。新增文件放在工程旁的独立 `merge-*` 目录，引用同步改写，原文件保留。缺少可复用素材时选择仍保留原文件的工程。若本地素材已被替换，请先核对指纹。校验失败或合并期间工程被另一个进程写入时，本次合并不会覆盖原工程。
6. 成功合并后可用 Ctrl+Z 撤销整次合并。为支持重做，撤销不删除已导入的文件。独立解包需要完整素材所占的磁盘空间，素材总量上限 32 GiB。只打开可信来源的工程，分享前核对外部引用。

~~~powershell
cargo run --release --locked -- new project.aaproj
cargo run --release --locked -- pack examples/legacy-stage.anime converted.aaproj
cargo run --release --locked -- estimate examples/stage.aaproj
cargo run --release --locked -- share examples/stage.aaproj full.aapack
cargo run --release --locked -- extract full.aapack receiver
cargo run --release --locked -- share examples/group-effects.aaproj delta.aapack receiver/project.aaproj
cargo run --release --locked -- extract delta.aapack updated receiver/project.aaproj
~~~

## 当前进度

查看[功能还原清单](docs/feature-audit.md)。清单按模块列出已实现、部分实现和未实现的功能，附上游源码位置、本地实现或建议落点、验收目标及补齐顺序。原生工程格式、协作和 Agent 扩展单独统计。

- 原生编辑器有工程、图层、素材、剧本、时间轴和 Agent 面板。画布支持选择、拖动、旋转和缩放，方向键微调，Shift 加速，空格播放，Ctrl+S 保存，Ctrl+Z 撤销。
- 支持插入文字、图片、色块、组合、灯光和遮罩，编辑对白、旁白、演出段、镜头和动作。可以导入录音或配置本地 HTTP TTS 地址，默认 http://127.0.0.1:7860/synthesize。配音服务需要用户另行提供，与 DeepSeek 密钥独立。
- Rust 时间轴与 GPU 管线用于预览和导出。支持保存 PNG，按集导出 MP4。项目内使用相对素材路径，打开旧项目时保留素材目录。
- 动作面板可以编辑变换、透明度、序列帧与特效轨道，支持分裂关键帧、缓动和按部件别名绑定自定义预设。绑定限定在当前角色内，重名歧义会报错。复制组合会重新分配子图层 ID，并更新内部引用。
- [FLA/XFL 场景导入](docs/imports.md#animate-stage)可将图层、嵌套元件和基础补间转换为可编辑对象。试用[双场景样例](examples/animate-stage/DOMDocument.xml)、[可编辑矢量示例](examples/animate-vector/DOMDocument.xml)和[笔刷、形状分裂、元件遮罩与分支引导线示例](examples/animate-advanced/DOMDocument.xml)。
- 素材面板支持按名称或标签搜索、人物模板、演员与旁白音色。属性面板可以导入元件图片、说话帧和序列帧。剧本面板可以批量合成本场未配音台词。已有同名 `.timing.json` 时按语音片段控制表情和语音同步动作，缺少时间文件时本地按 10 ms 窗口分析录音停顿，无法解码时按台词整段播放。新配音和新导入录音会生成时间文件。跨目录另存会复制语音时间文件。
- 自动对口型：在「人物 → 模型 → 自动对口型」选择嘴巴图层，按每个阶段分别配置简单开合、智能五嘴型、循环动画或独立嘴型图层。序列帧、表情说话帧及导入的多帧 Animate 元件均从第 1 帧编号。旧版已上场模型可在选中嘴巴图层后使用「属性 → 自动对口型 · 本场覆盖」。不要把独立嘴型图层模式用于整个人物，它会切换所选层的显隐。
- 给对白指定说话人，再导入录音或生成配音。AniCraft 按 25 Hz 从本地音频估计待机、张嘴、横嘴、圆嘴、闭唇，合并连续相同姿势，按毫秒保存至对白的 `ttsConfig.aaLipKeys`。这不是中文音素强制对齐。旧配音在「剧本 → 配音设置 → 口型轨道」重新分析；无关键帧则按有声区间开合。可调整阈值与保持帧数后重新分析（替换手调结果），或直接调整时间、嘴型、插入及删除关键帧。时间轴高度足够时在音频下显示口型，切换到演出后拖动预览。布景不应用口型，原始 FLA/XFL 不会被改写。
- 原生渲染支持组合排序、遮罩、正片叠底、渐变文字、圆角底色、环境光及最多 8 个局部光源。音频暂停后从断点恢复，播放命令从头开始。

### 工程兼容与验证范围

读写 `.anime` 2.x JSON，同时识别旧 `screenplays`。同一集同时有两种场景数据时优先读取旧表，保存时同步两处。桌面导入保留原工程。

[旧结构回归样例](examples/legacy-stage.anime) 由本项目的月亮示例生成，包含嵌套组合、眨眼轨道、渐变标题、点光和聚光。用副本打开，选择演出并播放，可检查眼睛的缩放和镜头运动。该样例在 Windows 原生窗口启动、退出时文件哈希不变，并已导出 1280 × 720、140 帧的 H.264 / AAC 视频。原仓库自带的 demo 为空场景列表，只验证了启动和文件不变。

8 套系统走跑动作使用上游目录转换出的 40 条轨道，保留部件名称、时长和关键帧。动作面板与剧本面板共用 20 种缓动选项。波浪和飘带采用顶点网格，支持方向、频率、分段和衰减。支持多重遮罩交集、石化扩散、发光、运动模糊、破碎、呼吸、抖动、漂浮、果冻和挤压。配乐可选择起止场景和剧本段，淡入淡出按秒设置。

### 多特效、变换和动作工作台

打开 [嵌套引用示例](examples/linked-nodes.aaproj)，选中「合成」后点「编辑共享定义」查看内层子图。也可打开 [彩色光轨示例](examples/grouped-nodes.aaproj)，在「节点合成 · 余辉」轨道打开节点编辑器，切换到「选中节点」查看各阶段。可载入 [柔光子图](examples/soft-light.xml) 或安装 [导出的独立插件](effects/org.animationagent.example.softlight-1.0.0)。

打开 [图后采样与反馈示例](examples/post-feedback.aaproj)，播放并来回拖动时间轴。场景会在后台预热，重开工程可复用已有的磁盘检查点。在「命令 → 特效插件」里可查看缓存用量、磁盘恢复位置和上次定位渲染帧数。节点输入可选「图前」和「图后」，旧工程的对象输入继续使用图前采样。

打开 [节点合成示例](examples/feedback.aaproj)，在「演出」模式播放。选择图层「节点合成 · 余辉」，展开「动作」中的同名动画和第一条轨道，点击「打开节点编辑器」实时预览拖影，应用后才会写入轨道。该示例不依赖外部素材。

打开 [特效与路径示例](examples/effects-path.aaproj)，点击播放。标题依次应用飘带、发光和运动模糊，副标题叠加飘带和发光。选中「标题」，打开右侧「动作」中的「标题浮动」，可以操作以下工具。

- **轨道管理**。同一动画中的像素特效从上到下依次执行，支持上移、下移、禁用、复制和移除。每层使用上一层输出，最终合成时应用透明度、遮罩、光照与混合模式。变换类特效参与姿态计算。持续性特效不会在默认一秒后中止。
- **关键帧时间条**。在变换或透明度轨道拖动圆点调时间，Shift 吸附到归一化时长的 1%。可复制帧，点击空白处设置游标，再粘贴到同类型轨道。插入姿态时采样现有动画，已有帧不会被覆盖。调整轨道中心时同时补偿关键帧的入帧与出帧位移。
- **路径与洋葱皮**。展开首条变换轨道，点击「编辑运动路径与洋葱皮」。拖动画布圆点改变位移，方向键微调，Shift 加速，Delete 删除当前帧并保留至少一帧，Esc 退出。蓝色代表过去，绿色代表未来，前后分别可显示 0–3 帧。路径模式单独预览所选轨道，辅助图形不会进入工程或视频。
- **布景**。Alt 拖动黄色中心可换轴并保持当前图像位置。Shift 旋转按 15° 吸附。Ctrl 点击或在图层列表勾选多个对象，可对齐、按中心分布或在同一父级中嵌套组合。属性面板可直接更换父组合，保留布景的世界变换。零缩放父级和循环引用会被拒绝。

兼容说明：工程中的 `aaShearX` 表示旋转前的非对角变换系数，`aaMuted` 为轨道禁用标记。改组保留当前布景姿态，不会自动重写所有历史剧本动作。

### 组合合成与像素校准

打开 [组合特效示例](examples/group-effects.aaproj)，播放「标题组合」。副标题先执行自身动作，再和主标题一起应用飘带、发光和运动模糊。可在组合动作中禁用单条轨道观察差异。

实体组合（`entity`）按局部边界从内向外离屏合成，使用预乘透明度保存中间结果，整组应用特效、透明度与遮罩。旧工程中未指定模式且带特效的组合也走此路径。`union` 保留成员跨组排序与逐成员特效。中间纹理长边上限为 4096 像素，发光半径上限为 64 像素，大半径会增加 GPU 采样开销。

发光和运动模糊按播放器的静态参数采样。已加入 [GLSL 参考帧与校准说明](crates/app/data/calibration/README.md)，可运行 `cargo test pixel_reference -- --nocapture` 复测。波浪与飘带按原项目网格顶点公式独立计算水平和垂直轮廓，检查逐像素覆盖。双向折叠与破碎先合成重叠区域，再应用对象透明度。破碎沿用原项目的二次淡出曲线，碎片在像素空间旋转，密度支持 1–20。测试还检查追加零速度运动模糊后半透明碎片、双向飘带和发光的输出是否保持一致。已对比一个多层场景在 5 个时间点的 RGBA，最大通道误差为 1。

原项目工作台的破碎只叠加透明度。未设置 `aaFragments` 的轨道使用这一表现，包括旧版 AnimationAgent 工程。要显示实体碎片，在动作面板的破碎轨道勾选「碎片飞散」，可调密度、力度和随机种子。飞散是本项目扩展，采用带重力的抛物线与独立自旋，同一时刻直接求值，无需从头播放。

本项目使用相同内容的旧版和原生示例分别导出视频，解码后的 140 帧画面逐帧一致。该验证覆盖本渲染器的两个输入格式。仍需真实复杂上游工程验证跨编辑器表现。外部 TTS 服务和安装包未在本轮验证。

## 内置 Agent 和 MCP

**[Streamable HTTP 与桌面直连](docs/mcp-http.md)**：右下角 MCP → 启动本机 HTTP 服务 → 复制 HTTP 配置，直接操作当前文档。也可用 `mcp-http` 无窗口运行。下文独立进程和手动重新加载说明针对 stdio。

在欢迎页或右侧 Agent 标签打开[AI 设置](docs/agent.md)，可配置 OpenAI 兼容地址、密钥、模型、系统提示词和上下文压缩。默认使用 deepseek-flash，官方地址可留空密钥以读取 DEEPSEEK_API_KEY。调用会把场景和相关对话发送至所选服务，可能产生费用。langchain_rs 0.0.2 的提示模板和消息类型在 vendor/langchain_rs 中，工具循环、并发与写入由本项目实现。

打开工程或素材，点击右下角 **MCP → 复制配置**，将所需条目合并到外部客户端的 `mcpServers`，不要覆盖已有配置。也可按 [mcp.example.json](mcp.example.json) 修改绝对路径并移除不需要的服务。每个 stdio 进程绑定一个磁盘文件，换文件时要更新配置并重连。只对可信客户端启用写入和派发，派发可能产生模型费用。

灰色表示未检测到外部会话，绿色数字表示当前文件已完成握手且进程仍持有连接锁的会话数，黄色问号表示状态读取失败。状态按约两秒刷新，要求客户端和桌面程序共享用户临时目录。「连接自检」临时启动只读探测，不计入在线数，不派发任务。内置聊天也不计入。

| 服务 | 工具 | 用途 |
| --- | --- | --- |
| mcp-editor | list_scenes、read_scene、apply_commands | 查询场景、取得 revision、提交命令。内置 Agent 通过进程内调用共享工具实现，只能访问本场景。 |
| mcp-agent | delegate_scenes | 外部客户端派发子任务，内置 Agent 无此工具。 |
| mcp-source | read_source、navigate_source、apply_source_edits、save_source_copy | 独立编辑 FLA、XFL 或 AniCraft 素材，新建同级 `.anicraft` 副本。 |

工程编辑前先保存桌面修改，外部提交后用「文件 → 从磁盘重新加载」。素材服务不读取桌面未保存的内容：先 `read_source`，后续操作带上最近快照的 `document`、`revision` 和 `frame`。`navigate_source` 每次传 `enter_symbol`、`exit_symbol: true` 或 `seek`（从零开始）之一。`apply_source_edits` 使用[批量编辑格式](docs/animate-design/IMPLEMENTATION.md)，只改变服务内存；断开前需要显式调用 `save_source_copy` 才保留结果。服务不会覆盖原件或自动替换工程引用。

Windows Release 实测脚本：`python packaging/windows/mcp_smoke.py <测试FLA路径>`（需 Python mcp 包）。只编辑临时副本，Agent 仅握手、Ping 和工具发现。

先调用 read_scene 获取 revision，再传入以下结构。支持 title、narrate、dialogue、text、remove、action、set_setup、set_script。结构参考 [editor.rs](crates/app/src/project/editor.rs) 和 [上游剧本类型](https://github.com/wormsun/FunnyAnimationAssitant/blob/HEAD/src/types/screenplay.ts)。

```json
{"scene":"scene_1","revision":"从 read_scene 返回值复制","commands":[{"op":"narrate","id":"n1","text":"天亮了。"}]}
```

派发时每个场景可使用不同的指令。

```json
{"jobs":[{"scene":"scene_1","task":"把标题改为清晨"},{"scene":"scene_2","task":"加一句反转旁白"}]}
```



## 源码导航

[程序入口](crates/app/src/main.rs) 负责解析启动参数和分发命令。各目录的 `mod.rs` 是模块入口。

| 目录 | 职责 |
| --- | --- |
| [desktop](crates/app/src/desktop) | 桌面窗口、画布、播放控制、素材与时间线面板。属性和剧本编辑在 `inspector/`，动作和轨道在 `motion/` |
| [project](crates/app/src/project) | 工程文档、编辑命令、历史记录、旧工程读写和 ZIP 打包 |
| [engine](crates/app/src/engine) | 时间线求值、媒体处理和导出 |
| [render](crates/app/src/render) | GPU 初始化、仿射变换、文字栅格化、帧合成和 WGSL 着色器 |
| [automation](crates/app/src/automation) | 内置 Agent 和 MCP 服务 |
| [tests](crates/app/src/tests) | 工程兼容性、时间线、变换和渲染回归测试 |
