# Windows x64 安装包

两包共用标准 Release 主程序，差异仅在随附编码工具及其许可文件。版本号读取 Cargo 工作区。详见 [FFmpeg 分析及定制设计稿](../../docs/ffmpeg-design.md)。

| 安装包后缀 | 内容与适用情况 |
| --- | --- |
| `windows-x64-setup.exe` | 完整版，沿用原文件名。自带 tools/ffmpeg.exe、构建信息、许可说明及 GPLv3 文本 |
| `windows-x64-no-ffmpeg-setup.exe` | 不附带上述四个文件。编辑、预览和 PNG 可直接使用。导出 MP4 需自行提供含 libx264 和 AAC 的 FFmpeg |

两版都安装 animation-agent.exe 和[六个同目录 DLL](../../docs/modules.md)。两版均优先使用程序旁的 tools/ffmpeg.exe，再通过 PATH 查找。共用安装位置和卸载入口，不用于并排安装。无内置版不会主动删除原目录中已有的 FFmpeg。若要从完整包切换到纯外部编码器，先备份修改过的示例并卸载完整版。

## 构建和验证

在仓库根目录使用 PowerShell 7、Rust x64 MSVC 和 NSIS 3。默认生成两包，需准备可独立运行的静态 ffmpeg.exe。只生成无内置版时，构建机无需 FFmpeg。

```powershell
pwsh -NoProfile -File packaging/windows/build.ps1
pwsh -NoProfile -File packaging/windows/smoke.ps1 -Installer target/dist/AnimationAgent-0.1.0-windows-x64-setup.exe
pwsh -NoProfile -File packaging/windows/smoke.ps1 -Installer target/dist/AnimationAgent-0.1.0-windows-x64-no-ffmpeg-setup.exe
```

- `-Variant Both` 为默认值，也可指定 `-Variant WithFFmpeg` 或 `-Variant NoFFmpeg`。可传 `-Offline` 禁用 Cargo 联网。用 `-MakeNSIS` 和 `-FFmpeg` 指定编译器与编码器路径。构建只复制已有工具，不编译 FFmpeg。
- 输出为 target/dist 内的安装程序和各自的 .files.json 哈希清单。打包前检查 examples 和 effects 下只放可发布文件。无内置版的导出冒烟测试需要 PATH 提供 FFmpeg。
- 默认安装在当前用户的 LocalAppData/Programs/AnimationAgent，创建开始菜单入口及卸载信息。升级前关闭运行中的编辑器。随附示例和插件源码属于安装文件，修改前先另存副本。卸载只删除清单中的文件和卸载器。用户自行安装的特效位于独立的 LocalAppData/AnimationAgent/effects。
- smoke.ps1 在随机临时目录调用 /NOINTEGRATION，跳过快捷方式和卸载注册信息，逐文件核对 SHA-256。先核对音频 DLL 解码、中文文件名和缺失模块提示，随后启动编辑器，用隔离的用户目录加载旧照片插件，导出 MP4 并校验解码首像素，最后卸载并确认额外的用户文件仍在。
- 默认产物未签名。不随包分发调试符号、密钥或构建缓存。正式对外分发前需核对所选 FFmpeg 构建及依赖的许可证和对应源码交付，脚本会附上构建信息、许可说明和 GPLv3 文本。
