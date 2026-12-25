# AnimationAgent

AnimationAgent 是一款面向 Windows x64 的 2D 动画编辑器。你可以从一段剧本开始，给角色分配模型和声音，在时间轴上编排动作、口型与字幕，再插入视频、混音并导出成片。手动制作不需要配置 AI 服务。

[使用指南](packaging/windows/user-guide.md) · [文档索引](docs/README.md) · [功能清单](docs/feature-audit.md) · [开发计划](docs/TODO.md)

## 快速上手

完整版和精简版都带有 FFmpeg、剧本工作台和 CPU 推理程序，均不预装 AI 模型。**两版的区别是字体**：完整版附带三款开源字体，精简版使用系统已安装的字体。

1. 启动 `animation-agent.exe`，选择「文件 → 打开示例工程」，试用《月亮也加班》。
2. 在「布景」中摆放角色和道具，切到「演出」查看动作。按空格播放或暂停。
3. 在「文件 → 导出」中检查当前场景，选择画幅和编码器，导出整集或时间轴上标记的区间。

**标题出现星号时，请按 Ctrl+S 保存。** 默认只自动创建恢复快照，可在设置中开启空闲自动写回。 日常编辑用 `.aaproj`；换电脑或发给别人时，用「文件 → 打包与分享 → 完整打包」生成含素材的 `.aapack`。桌面端打开 FAA 工程文件（`.anime`）后，首次保存会创建原生工程，保留原文件。[工程格式与差量协作](docs/project-files.md)

## 按任务查找

| 我想做什么 | 从这里开始 |
| --- | --- |
| 把灵感或小说写成剧本 | 在独立的[剧本工作台](docs/screenplay-workbench.md)中确认提纲、分场和正文，将 `.aascript` 导入动画编辑器。 |
| 搭建场景、制作角色动画 | [导入图片、分层素材和 FLA/XFL](docs/imports.md)，使用[画布和时间轴](docs/ext05-video-assets.md)对齐对象、编辑关键帧。 |
| 配音、对口型、加字幕 | 配置[语音服务](docs/ai-api.md)，按台词和音频生成[字幕](docs/subtitles.md)，调整字体、描边和时间。 |
| 插入广告或画中画 | [截取视频片段](docs/ext05-video-assets.md)，设置缩放、转场、定格和原声，再添加[水印或角色进度条](docs/video-overlays.md)。 |
| 批量导出成片 | 选择[导出预设与编码器](docs/ffmpeg-design.md)，输出 MP4 或 MOV。自动模式下 H.264 硬件编码不可用时回退到 CPU。 |
| 用 AI 或外部工具编排动画 | 配置[内置动画助手](docs/agent.md)，或从右下角 MCP 按钮连接[外部客户端](docs/mcp-http.md)。另见 [MCP 操作示例](skills/animationagent-mcp/SKILL.md)。 |
| 扩展视觉效果 | [使用节点编辑器或开发特效插件](docs/effects/README.md)。 |

## 从源码运行

使用 Windows x64、Rust MSVC 工具链和 Visual Studio C++ 构建工具。在仓库根目录用 PowerShell 构建整个工作区，确保同时生成应用所需的 DLL：

```powershell
cargo build --workspace --release --locked
New-Item -ItemType Directory -Force .\target\release\tools | Out-Null
Copy-Item .\packaging\windows\ffmpeg\ffmpeg.exe .\target\release\tools\
.\target\release\animation-agent.exe
```

独立剧本工作台为 `target/release/screenplay.exe`。运行测试：`cargo test --workspace --locked`。另见[模块部署](docs/modules.md)和[构建 Windows 安装包](packaging/windows/README.md)。

## 许可与致谢

原创代码采用 [AGPL-3.0-only](LICENSE)。编辑流程和 FAA 工程兼容性参考了 [FunnyAnimationAssitant](https://github.com/wormsun/FunnyAnimationAssitant)。第三方代码、字体与工具的许可见 [NOTICE](NOTICE) 和 [FFmpeg 分发说明](docs/ffmpeg-media.md)。
