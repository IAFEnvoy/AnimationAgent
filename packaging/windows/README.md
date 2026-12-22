# Windows x64 安装包

两包共用标准 Release 主程序，差异仅在随附编码工具及其许可文件。版本号读取 Cargo 工作区。详见 [FFmpeg 分析及定制设计稿](../../docs/ffmpeg-design.md)。

| 安装包后缀 | 内容与适用情况 |
| --- | --- |
| `windows-x64-setup.exe` | 完整版，沿用原文件名。自带 tools/ffmpeg.exe、构建信息、许可说明及 GPLv3 文本 |
| `windows-x64-no-ffmpeg-setup.exe` | 不附带上述编码工具和对应许可文件。编辑、预览和 PNG 可直接使用。导出 MP4 需自行提供含 libx264 和 AAC 的 FFmpeg |

安装目录不分发 `packaging/`。`examples/` 只保留 `stage.aaproj` 和 `chimes.wav`；自动化测试从源码仓库读取其余样本。第三方许可按 `项目简写-LICENSE-协议.txt` 命名，未知协议不加后缀；NOTICE、PATENTS、构建记录独立保留。根目录 LICENSE 和 NOTICE 属于主程序。

两版都安装 animation-agent.exe、screenplay.exe、CPU 推理组件和[五个应用模块 DLL](../../docs/modules.md)。两版均优先使用程序旁的 tools/ffmpeg.exe，再通过 PATH 查找。共用安装位置和卸载入口，不用于并排安装。无内置版不会主动删除原目录中已有的 FFmpeg。若要从完整包切换到纯外部编码器，先备份修改过的示例并卸载完整版。

开始菜单提供 AnimationAgent 和 AnimationAgent Script 两个入口。升级原安装目录时清理旧的 `aa_screenplay.exe`、`aa_infer.exe`；外部脚本请改用 `screenplay.exe`、`infer.exe`。两个编辑器共用同目录唯一一份 `aa_agent.dll`，退出动画编辑器不会终止剧本生成。

## 文件关联

安装向导的“选择组件”页可分别勾选下列关联。选项仅对当前用户生效，升级时沿用上次勾选状态；再次运行安装包可调整。首次静默安装使用下表默认值。`/NOINTEGRATION` 跳过关联、开始菜单和卸载注册，供隔离安装测试使用。

| 格式 | 首次默认 | 打开命令 |
| --- | --- | --- |
| `.aaproj` 动画工程 | 勾选 | `animation-agent.exe desktop "%1"` |
| `.aapack` 分享包 | 勾选 | `animation-agent.exe desktop "%1"` |
| `.aascript` 剧本设计稿 | 勾选 | `screenplay.exe --open "%1"` |
| `.anime` FAA工程文件 | 不勾选，仅加入“打开方式” | `animation-agent.exe desktop "%1"` |

安装器注册当前用户的 ProgID、文件图标和打开命令。不覆盖已有默认程序，不改 Explorer 的 UserChoice。若双击仍由其他应用打开，请在 Windows 的“打开方式”里手动选择对应程序。取消勾选或卸载只清理本程序的关联，不删除用户文档。不会接管 FLA、XFL 等外部素材格式。

运行 `pwsh -File packaging/windows/test-associations.ps1` 可用临时 HKCU 子树验证安装、升级保留选择、命令引用和卸载；可传 `-MakeNSIS` 指定编译器。测试不会改真实扩展名注册或开始菜单。

## 定制 FFmpeg

完整包的 `tools/ffmpeg.exe` 使用自编 FFmpeg 8.1 的 [media profile](../../docs/ffmpeg-media.md)，含本地视频解码：Windows x64 静态 EXE，支持 libx264、AAC 以及 NVENC/QSV/AMF 的 H.264 硬件编码，不含 ffprobe/ffplay、网络协议和采集设备。当前仓库固定文件为 `packaging/windows/ffmpeg/ffmpeg.exe`，15,757,312 字节，SHA-256 由 `build.ps1` 校验；仅保留 libx264/AAC 的 minimal profile 为 3,843,072 字节，尚未随包发布。

pro profile 在 gpu 基础上增加 libx265（Main10）与 prores_ks/MOV，EXE 为 12,653,568 字节。编辑器支持 ProRes 422 HQ MOV 与 H.265 10bit MP4，均使用 CPU；H.264 保留硬件加速。最近用 8 帧 1920×1080、30 fps、纯色画面加 48 kHz 双声道 AAC 测量，ProRes HQ MOV 为 190,692 字节，HEVC Main10 MP4 为 5,647 字节（约 33.8 倍）；两份产物均可被完整 FFmpeg 无错解码、视频同为 8 帧且解码音频 PCM 一致。纯色样片只验证链路，不代表真实内容码率或画质。

旧的三个 profile 均来自 `IAFEnvoy/FFmpeg-Builds` 的 FFmpeg 8.1 构建配方（FFmpeg `fc652537fd46`）：minimal/gpu 使用 `master` 分支（`86e4646` / `319c449`，run 50594384781 / 50595245576），pro 使用 `codex/measure-pro-export` 分支（`bf16679`，run 50607074255）。configure 均启用 GPLv3+，随附 GPLv3 文本并自报 `GPL version 3 or later`；对外分发须按 GPLv3 提供对应源码与构建配方。详见 [FFmpeg 分析及定制设计稿](../../docs/ffmpeg-design.md)。

## 构建和验证

在仓库根目录使用 PowerShell 7、Rust x64 MSVC 和 NSIS 3。默认生成两包，默认使用仓库中的 `packaging/windows/ffmpeg/ffmpeg.exe` 并校验 SHA-256。只生成无内置版时，构建机无需 FFmpeg。

```powershell
pwsh -NoProfile -File packaging/windows/build.ps1
pwsh -NoProfile -File packaging/windows/smoke.ps1 -Installer target/dist/AnimationAgent-0.1.0-windows-x64-setup.exe
pwsh -NoProfile -File packaging/windows/smoke.ps1 -Installer target/dist/AnimationAgent-0.1.0-windows-x64-no-ffmpeg-setup.exe
```

- `-Variant Both` 为默认值，也可指定 `-Variant WithFFmpeg` 或 `-Variant NoFFmpeg`。可传 `-Offline` 禁用 Cargo 联网。用 `-MakeNSIS` 和 `-FFmpeg` 指定编译器与编码器路径。构建只复制已有工具，不编译 FFmpeg。
- 输出为 target/dist 内的安装程序和各自的 .files.json 哈希清单。打包前检查 examples 和 effects 下只放可发布文件。两版的冒烟测试均使用 PATH 中的完整 FFmpeg 解码成品并检查像素，内置版只负责导出。
- 默认安装在当前用户的 LocalAppData/Programs/AnimationAgent，创建开始菜单入口及卸载信息。升级前关闭运行中的编辑器。随附示例和插件源码属于安装文件，修改前先另存副本。卸载只删除清单中的文件和卸载器。用户自行安装的特效位于独立的 LocalAppData/AnimationAgent/effects。
- smoke.ps1 在随机临时目录调用 /NOINTEGRATION，跳过快捷方式和卸载注册信息，逐文件核对 SHA-256。先核对音频 DLL 解码、中文文件名和缺失模块提示，随后启动编辑器，用隔离的用户目录加载旧照片插件，导出 MP4 并校验解码首像素，最后卸载并确认额外的用户文件仍在。
- 默认产物未签名。不随包分发调试符号、密钥或构建缓存。正式对外分发前需核对所选 FFmpeg 构建及依赖的许可证和对应源码交付，脚本会附上构建信息、许可说明和 GPLv3 文本。

### 本地 AI 运行库
构建机需准备 Windows x64 的 `onnxruntime==1.28.0` CPU wheel，默认从构建机 Python 环境定位，也可用 `-OrtRoot` 或 `AA_ORT_ROOT` 指向解压后的 onnxruntime 目录（含 capi/onnxruntime.dll、LICENSE、ThirdPartyNotices.txt）。构建校验 DLL 的 SHA256。终端用户不需要 Python。安装包只收录运行库、许可、infer.exe 和 models.json，不收录权重。不要把模型放在 examples 或 effects 目录。

## SP06 双进程验收

先构建两版，再按顺序执行，不要同时运行打包与验证构建。`test-generation.ps1` 使用安装包中的主程序、共享 DLL 和单独的 `smoke-sp06` 验证版工作台，生成原创 120 章夹具并选取前 8 章，使用本机模拟服务。验证构建使用独立 target 目录，测试结束后核对已安装工作台哈希并清理验证构建。`smoke.ps1` 增加 `-ScriptFixture` 时只复制测试稿，检查正式双开、离线重开及卸载保留。窗口响应时间不是精确首帧时间。

```powershell
$base = 'target/dist/AnimationAgent-0.1.0-windows-x64'
./packaging/windows/test-associations.ps1
./packaging/windows/test-generation.ps1 -Installer "$base-setup.exe"
# 使用上一步 SP06 evidence 输出目录下的 results/fixtures/sp06.aascript
$draft = Read-Host '测试稿路径'
./packaging/windows/smoke.ps1 -Installer "$base-setup.exe" -ScriptFixture $draft
./packaging/windows/smoke.ps1 -Installer "$base-no-ffmpeg-setup.exe" -ScriptFixture $draft
```

## 升级与交付回归

- `retired.csv` 来源于历史安装包 `.files.json`，只收录不再分发的旧路径与 SHA-256。注册安装目录匹配时，由安装器临时释放 `retire.ps1` 做非递归清理。修改过的旧插件按整组保留；内容不匹配、重解析点、脚本不可用则保留，不把脚本装到程序目录。`test-associations.ps1` 使用隔离注册表和临时安装目录验证。
- 安装根目录的 README 来自 `user-guide.md`，不复制仓库开发者 README。`smoke.ps1` 校验说明链接、柔光目录、许可、标准推理握手和设备加载，并启动关于页。
- 先运行 `cargo test --release --workspace --locked` 生成测试程序，再运行 `./packaging/windows/smoke.ps1 -Installer <setup.exe> -Serial -ScriptFixture <文件.aascript>`。`-Serial` 用安装目录中的 Agent DLL 副本、本机模拟服务和 Release 测试程序连续生成两集，按顺序回导后核对重开、重复导入。不是 UI 自动点击生成，也不会调用付费模型。
- 用 Python 3.11+ 执行 `python packaging/windows/check-sources.py <media-sources.zip>` 校验原始 Actions 下载文件、依赖归档和 Git 提交。不能以此替代对应源码重建或永久分发。
- 发行包不复制 `docs/`。只从仓库 `skills/` 白名单复制 `animationagent-mcp`、`animationagent-effects` 的 `SKILL.md`；插件的 `references/` 由构建脚本从渲染源码补齐。不会替用户修改外部 Agent 的配置。`smoke.ps1` 从安装版 Skill 提取示例 XML 和 WGSL，验证实际导出的灰度像素。
