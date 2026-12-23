# AnimationAgent 文档索引

[0.1.0 制作流程、格式与发布检查](production.md)

| 要做的事 | 从这里开始 |
| --- | --- |
| 安装与启动 | [项目 README](../README.md) · [使用指南](../packaging/windows/user-guide.md) |
| 离线验证 | [双角色两集成片](production-smoke.md) · [运行时升级与 OpenVINO 分设备验证](openvino.md) |
| 跨工程素材与验收 | [全局素材库设计](global-library.md) · [GPU 与视频回归](qa-batch.md) |
| 工程格式、分享和差量协作 | [工程与分享](project-files.md) |
| 分章改编、审校与导入剧本 | [剧本工作台](screenplay-workbench.md) |
| 剪辑、混音和成片检查 | [视频剪辑](ext05-video-assets.md) · [字幕](subtitles.md) · [水印与进度条](video-overlays.md) |
| 连接外部客户端 | [MCP 服务](mcp-http.md) · [Skill 示例](../skills/animationagent-mcp/SKILL.md) |
| 桌面快捷操作、添加命令 | [桌面快速命令](desktop-commands.md) |
| AI 配置、对话和 DeepSeek 思考回传 | [动画助手](agent.md) |
| 接手任务、核对遗漏 | [待办与验收索引](TODO.md) |
| 对照上游逐项补齐功能 | [功能还原清单](feature-audit.md)，按编号查上游实现和本地入口 |
| 导入外部素材 | [素材导入指南](imports.md) · [Animate 样本取证及设计](animate-import.md) |
| 编辑节点、编写和分发插件 | [特效插件](effects/README.md) |
| 比较原始渲染结果 | [参考帧与校准方法](../crates/app/data/calibration/README.md) |
| Windows 构建、模块职责和性能 | [主程序与五个模块 DLL](modules.md) |
| 音频解码、DLL 部署和 C ABI | [音频模块](audio-abi.md) |
| 选择编码器和发布方式 | [FFmpeg 设计](ffmpeg-design.md) · [Windows 打包](../packaging/windows/README.md) |

上游差异在还原清单中维护唯一状态。新设计、限制、后续验证在 TODO 中给出入口和验收条件。修改功能时同时更新操作说明、对应编号和测试证据。不要提交用户的付费素材、下载包或本地密钥。
