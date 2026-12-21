# 阶段回归：d074b51（不使用用户素材）

使用仓库示例、合成视频和本机模拟服务。没有调用付费接口。原始记录在本机 `target/qa-stage/`，以以下复测日志为准。

| 范围 | 结果与证据 |
|---|---|
| Release 工作区 | `cargo test --workspace --release --locked --offline --no-fail-fast -- --test-threads=4`：521 通过，0 失败，14 默认忽略。首次 op3 内部重建 aa_project.dll 遇文件占用，停止交叉运行后复测通过，见 `retest.log`。 |
| 双版本 | `build.ps1 -Suffix -qa -Offline`。完整版 116 文件、无内置版 109 文件，逐文件哈希、卸载保留用户文件、工作台独立重开、模块缺失、插件导出通过。`full.log`、`lite.log`、`full-video.log`、`recovery.log`、`assoc.log`。临时安装使用 /NOINTEGRATION，关联测试使用临时 HKCU 子树，并非全新 Windows 虚拟机。 |
| 视频 | 新增 `python -B tools/video-project-smoke.py [--app 安装目录/animation-agent.exe]`。从合成视频引用生成原生工程，检查前进、回退、分享、移动原目录、解包重开、合成一致及 CPU 导出。Release 四轮后未见新增常驻 ffmpeg；安装版另跑一轮。不是同一编辑器内长期切换工程测试。见 `video.log` 和 `installed-final.log`。 |
| GPU 与成片 | Intel Arc 140T，GPU 专项 19 项 ×（串行一次、八线程三次）均通过。`gpu.log`、`concurrent-stage.log`、`video-overlays-smoke.log`。预热中缩放、49 次拖动、500 帧检查点通过。横竖屏、水印、进度条、字幕底部避让通过。安装版 auto 与 qsv 均输出 h264_qsv；强制 NVENC、AMF 返回明确错误且无目标文件。 |
| Agent 与剧本 | `agent-acceptance.log`、`extensions-final.log`、`extra.log`。stdio/HTTP、场景隔离、问答取消和重试、合成图、动画和人物事务通过。另跑默认忽略的三个 MCP/视频测试。`sp05-regression.log`、`sp05-hierarchy.log`、`sp06_editor-final.log`：独立测试版工作台、真实 DLL 与模拟服务完成长文索引、旧 DLL 降级、层级摘要及编辑器退出后继续生成。正式安装包未替换为测试版。SP07 只验证分章、范围、摘要、重写和跨集导入的分项测试，未跑连续两集完整链路。 |
| 编辑器 | `ui.log`、`panels.jpg`：两个窗口尺寸、九种面板截图；另测布局持久化、重复指针移动、缩略图替换、队列冲突及取消重试。静态截图不证明无闪烁。 |

本轮修正了安装测试对系统解码器的依赖、带后缀的包型识别、旧哈希与新增许可文件检查。仍需真实素材、真实语音供应商、其他厂商显卡、跨 DPI 人工交互、完整两集创作与逐集导入、长期资源增长及对应源码重建验证。未据此关闭这些 TODO。
