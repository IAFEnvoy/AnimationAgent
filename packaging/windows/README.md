# Windows x64 安装包

两包共用标准 Release 主程序，均附带 FFmpeg、构建信息和许可，差异仅在三款字体及其许可文件。版本号读取 Cargo 工作区。详见 [FFmpeg 分析及定制设计稿](../../docs/ffmpeg-design.md)。

| 安装包后缀 | 内容与适用情况 |
| --- | --- |
| `windows-x64-setup.exe` | 完整版，含霞鹜文楷、马善政楷书、站酷庆科黄油体及各自的 OFL 1.1 原文 |
| `windows-x64-lite-setup.exe` | 精简版，使用用户已安装的系统字体，无需另装 FFmpeg 即可导出 MP4 |

安装目录不分发 `packaging/`。`examples/` 只保留 `stage.aaproj` 和 `chimes.wav`；自动化测试从源码仓库读取其余样本。第三方许可按 `项目简写-LICENSE-协议.txt` 命名，未知协议不加后缀；NOTICE、PATENTS、构建记录独立保留。根目录 LICENSE 和 NOTICE 属于主程序。

两版都安装 animation-agent.exe、screenplay.exe、CPU 推理组件和[五个应用模块 DLL](../../docs/modules.md)。两版均优先使用程序旁的 tools/ffmpeg.exe，再通过 PATH 查找。共用安装位置和卸载入口，不用于并排安装。精简版不会主动删除原目录中已有的字体。要从完整版切换并释放字体空间，请先备份修改过的示例并卸载完整版。

完整版和精简版均可在“选择组件 → 创建桌面快捷方式”中独立选择主程序（默认勾选）和剧本工作台（默认不勾选）。升级沿用上次选择，取消勾选或卸载时清理对应快捷方式。静默安装用 `/DESKTOP=1` 或 `/DESKTOP=0` 控制主程序，`/SCRIPTDESKTOP=1` 或 `/SCRIPTDESKTOP=0` 控制剧本工作台。

开始菜单提供 AnimationAgent 和 AnimationAgent Script 两个入口。升级原安装目录时清理旧的 `aa_screenplay.exe`、`aa_infer.exe`；外部脚本请改用 `screenplay.exe`、`infer.exe`。两个编辑器共用同目录唯一一份 `aa_agent.dll`，退出动画编辑器不会终止剧本生成。

## 文件关联

安装向导的“选择组件”页可分别勾选下列关联。选项仅对当前用户生效，升级时沿用上次勾选状态；再次运行安装包可调整。首次静默安装使用下表默认值。`/NOINTEGRATION` 跳过关联、桌面快捷方式、开始菜单和卸载注册，供隔离安装测试使用。

| 格式 | 首次默认 | 打开命令 |
| --- | --- | --- |
| `.aaproj` 动画工程 | 勾选 | `animation-agent.exe desktop "%1"` |
| `.aapack` 分享包 | 勾选 | `animation-agent.exe desktop "%1"` |
| `.aascript` 剧本设计稿 | 勾选 | `screenplay.exe --open "%1"` |
| `.anime` FAA工程文件 | 不勾选，仅加入“打开方式” | `animation-agent.exe desktop "%1"` |

安装器注册当前用户的 ProgID、文件图标和打开命令。不覆盖已有默认程序，不改 Explorer 的 UserChoice。若双击仍由其他应用打开，请在 Windows 的“打开方式”里手动选择对应程序。取消勾选或卸载只清理本程序的关联，不删除用户文档。不会接管 FLA、XFL 等外部素材格式。

运行 `pwsh -File packaging/windows/test-associations.ps1` 可用临时 HKCU 子树验证安装、升级保留选择、命令引用和卸载；可传 `-MakeNSIS` 指定编译器。测试使用隔离桌面目录验证快捷方式及目标路径，不改真实桌面、扩展名注册或开始菜单。

## 定制 FFmpeg

两版的 `tools/ffmpeg.exe` 使用自编 FFmpeg 8.1 的 [media profile](../../docs/ffmpeg-media.md)，含本地视频及原声解码：Windows x64 静态 EXE，支持 libx264、AAC 以及 NVENC/QSV/AMF 的 H.264 硬件编码，不含 ffprobe/ffplay、网络协议和采集设备。当前仓库固定文件为 `packaging/windows/ffmpeg/ffmpeg.exe`，16,183,296 字节，SHA-256 由 `build.ps1` 校验；仅保留 libx264/AAC 的 minimal profile 为 3,843,072 字节，尚未随包发布。

pro profile 在 gpu 基础上增加 libx265（Main10）与 prores_ks/MOV，EXE 为 12,653,568 字节。编辑器支持 ProRes 422 HQ MOV 与 H.265 10bit MP4，均使用 CPU；H.264 保留硬件加速。最近用 8 帧 1920×1080、30 fps、纯色画面加 48 kHz 双声道 AAC 测量，ProRes HQ MOV 为 190,692 字节，HEVC Main10 MP4 为 5,647 字节（约 33.8 倍）；两份产物均可被完整 FFmpeg 无错解码、视频同为 8 帧且解码音频 PCM 一致。纯色样片只验证链路，不代表真实内容码率或画质。

旧的三个 profile 均来自 `IAFEnvoy/FFmpeg-Builds` 的 FFmpeg 8.1 构建配方（FFmpeg `fc652537fd46`）：minimal/gpu 使用 `master` 分支（`86e4646` / `319c449`，run 50594384781 / 50595245576），pro 使用 `codex/measure-pro-export` 分支（`bf16679`，run 50607074255）。configure 均启用 GPLv3+，随附 GPLv3 文本并自报 `GPL version 3 or later`；对外分发须按 GPLv3 提供对应源码与构建配方。详见 [FFmpeg 分析及定制设计稿](../../docs/ffmpeg-design.md)。

## 构建和验证

在仓库根目录使用 PowerShell 7、Rust x64 MSVC 和 NSIS 3。默认生成两包，默认使用仓库中的 `packaging/windows/ffmpeg/ffmpeg.exe` 并校验 SHA-256。

```powershell
pwsh -NoProfile -File packaging/windows/build.ps1
pwsh -NoProfile -File packaging/windows/smoke.ps1 -Installer target/dist/AnimationAgent-0.1.0-windows-x64-setup.exe
pwsh -NoProfile -File packaging/windows/smoke.ps1 -Installer target/dist/AnimationAgent-0.1.0-windows-x64-lite-setup.exe
```

- `-Variant Both` 为默认值，也可指定 `-Variant Full` 或 `-Variant Lite`。可传 `-Offline` 禁用 Cargo 联网。用 `-MakeNSIS` 和 `-FFmpeg` 指定编译器与编码器路径。构建只复制已有工具，不编译 FFmpeg。
- 输出为 target/dist 内的安装程序和各自的 .files.json 哈希清单。打包前检查 examples 和 effects 下只放可发布文件。两版的冒烟测试均隔离 PATH 中的 FFmpeg，使用随包编码器导出并解码成品、检查像素。
- 默认安装在当前用户的 LocalAppData/Programs/AnimationAgent，创建开始菜单入口及卸载信息。升级前关闭运行中的编辑器。随附示例和插件源码属于安装文件，修改前先另存副本。卸载只删除清单中的文件和卸载器。用户自行安装的特效位于独立的 LocalAppData/AnimationAgent/effects。
- smoke.ps1 在随机临时目录调用 /NOINTEGRATION，跳过快捷方式和卸载注册信息，逐文件核对 SHA-256。先核对音频 DLL 解码、中文文件名和缺失模块提示，随后启动编辑器，用隔离的用户目录加载旧照片插件，导出 MP4 并校验解码首像素，最后卸载并确认额外的用户文件仍在。
- 默认产物未签名。不随包分发调试符号、密钥或构建缓存。正式对外分发前需核对所选 FFmpeg 构建及依赖的许可证和对应源码交付，脚本会附上构建信息、许可说明和 GPLv3 文本。

### 本地 AI 运行库
构建机需准备 Windows x64 的 `onnxruntime==1.28.0` CPU wheel（cp313-cp313-win_amd64），默认从构建机 Python 环境定位，也可用 `-OrtRoot` 或 `AA_ORT_ROOT` 指向解压后的 onnxruntime 目录（含 capi/onnxruntime.dll、LICENSE、ThirdPartyNotices.txt）。构建校验 DLL 的 SHA256。终端用户不需要 Python。安装包只收录运行库、许可、infer.exe 和 models.json，不收录权重。不要把模型放在 examples 或 effects 目录。

## SP06 双进程验收

先构建两版，再按顺序执行，不要同时运行打包与验证构建。`test-generation.ps1` 使用安装包中的主程序、共享 DLL 和单独的 `smoke-sp06` 验证版工作台，生成原创 120 章夹具并选取前 8 章，使用本机模拟服务。验证构建使用独立 target 目录，测试结束后核对已安装工作台哈希并清理验证构建。`smoke.ps1` 增加 `-ScriptFixture` 时只复制测试稿，检查正式双开、离线重开及卸载保留。窗口响应时间不是精确首帧时间。

```powershell
$base = 'target/dist/AnimationAgent-0.1.0-windows-x64'
./packaging/windows/test-associations.ps1
./packaging/windows/test-generation.ps1 -Installer "$base-setup.exe"
# 使用上一步 SP06 evidence 输出目录下的 results/fixtures/sp06.aascript
$draft = Read-Host '测试稿路径'
./packaging/windows/smoke.ps1 -Installer "$base-setup.exe" -ScriptFixture $draft
./packaging/windows/smoke.ps1 -Installer "$base-lite-setup.exe" -ScriptFixture $draft
```

## 升级与交付回归

- `retired.csv` 来源于历史安装包 `.files.json`，只收录不再分发的旧路径与 SHA-256。注册安装目录匹配时，由安装器临时释放 `retire.ps1` 做非递归清理。修改过的旧插件按整组保留；内容不匹配、重解析点、脚本不可用则保留，不把脚本装到程序目录。`test-associations.ps1` 使用隔离注册表和临时安装目录验证。
- 安装根目录的 README 来自 `user-guide.md`，不复制仓库开发者 README。`smoke.ps1` 校验说明链接、柔光目录、许可、标准推理握手和设备加载，并启动关于页。
- 先运行 `cargo test --release --workspace --locked` 生成测试程序，再运行 `./packaging/windows/smoke.ps1 -Installer <setup.exe> -Serial -ScriptFixture <文件.aascript>`。`-Serial` 用安装目录中的 Agent DLL 副本、本机模拟服务和 Release 测试程序连续生成两集，按顺序回导后核对重开、重复导入。不是 UI 自动点击生成，也不会调用付费模型。
- 用 Python 3.11+ 执行 `python packaging/windows/check-sources.py <media-sources.zip>` 校验原始 Actions 下载文件、依赖归档和 Git 提交。不能以此替代对应源码重建或永久分发。
- 发行包只把 `packaging/windows/help/*.md` 安装到 EXE 旁的 `docs/`，不复制仓库开发文档。帮助中心按文件名排序，首行 `# 标题` 用于目录，文章互链使用同目录文件名。只从仓库 `skills/` 白名单复制 `animationagent-mcp`、`animationagent-effects` 的 `SKILL.md`；插件的 `references/` 由构建脚本从渲染源码补齐。不会替用户修改外部 Agent 的配置。`smoke.ps1` 从安装版 Skill 提取示例 XML 和 WGSL，验证实际导出的灰度像素。

### 第五批发布检查

- `pwsh -NoProfile -File packaging/windows/build.ps1 -AuditOnly`：仅使用已有 `target/release`，不调用 Cargo 或 NSIS，不更新发行文件。需 PowerShell 7、Python 3.11+、与正式构建相同的 ORT 目录和媒体组件。暂存两版并运行 `audit-release.py`，可用 `-Variant Lite` 或 `-Variant Full` 单独检查。正式构建在打包前执行同一检查。
- 审计覆盖 x64 PE 普通导入、应用模块集合、ORT 固定摘要及许可、内置媒体构建记录与 GPL 文本、第三方声明、字体与 OFL 配对、样例白名单、异常链接和部分非发行文件。普通导入按当前构建机 System32 检查，不能替代干净系统运行、动态加载测试、完整许可审阅和对应源码分发核验。自定义 `-FFmpeg` 需另审其来源、许可和依赖。
- 正式输出附 `.files.json` 和 `.sha256`（安装器、清单各一行）。对最终产物分别运行 `smoke.ps1`；在执行前检查随附摘要，安装后按清单校验内容和额外文件。签名或更改安装器后应重新生成摘要；摘要本身不是签名。只读复核新装目录：`python -B packaging/windows/audit-release.py <目录> --edition Full --manifest <安装器.exe.files.json>`。不要把升级后保留个人文件的目录当作干净安装进行全量比对。
- 安装前检查 x64 VC 运行库文件（缺少返回 2）；安装和卸载检查核心程序文件可写且未占用（失败返回 3）。不结束任何用户进程。静默卸载 `/S` 保留个人数据，显式 `/CLEARCACHE` 仅清两类规范命名的缓存，`/RESETLAYOUT` 仅重置 `workspaces-v1.json`。不递归删除用户目录。示例按内嵌原始摘要成对处理。PowerShell 不可用时保留无法验证的文件。`test-associations.ps1` 只编译临时测试夹具，使用独立注册表和模拟个人目录。

## 手动云端构建和发布

将 `.github/workflows/windows-release.yml` 和 `vendor/langchain_rs` 一起提交并推送到默认分支后，在 GitHub Actions → Windows installer and release → Run workflow 选择模式：

- `build`（默认）：只生成完整版、精简版及各自的文件清单和 SHA-256。下载名为 installers 的 Actions 附件。
- `draft`：仅 main 分支创建草稿，正式发布前需补充并验证 FFmpeg 对应源码的长期下载地址。
- `publish`：仅 main 分支，sources 必须填写可直接下载的永久 HTTPS 地址，工作流会校验固定源码包并写入发布说明。需允许 GitHub Actions 写入 Contents。

版本读取主程序 Cargo 元数据。目标为运行时的 commit，标签为 v 加版本号，不覆盖已有 Release。请先跑 build；草稿和已发布版本不重复新建。独立推理包仍由 Build offline runtime 工作流生成。
