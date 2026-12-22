# AnimationAgent 视频编码与 FFmpeg 定制设计稿

**正式内置 FFmpeg 8.1 media（Windows x64 静态版，GPLv3+）**。`packaging/windows/ffmpeg/ffmpeg.exe` 为 16,183,296 字节，`build.ps1` 固定校验 SHA-256 `2d8f4c580491f40599f96d851179af8b43dc2b492351efccaaaaf602ce4f51aa`。

实际验证命令、PE 依赖和还未关闭的对应源码发布门槛见 [PK01 验收记录](qa03-fx01-pk01.md#pk01无编码器恢复与发行边界)。

## 现有流程与证据

核对位置为 [导出与编码选择](../crates/app/src/engine/media.rs)、[编码器参数](../crates/app/src/engine/encoder.rs)、[渲染器](../crates/app/src/render/mod.rs)、[依赖配置](../crates/app/Cargo.toml) 和 [打包脚本](../packaging/windows/build.ps1)。

1. Rust 时间轴求值，wgpu 在 GPU 上完成图层、特效、镜头与合成。Windows 可用 DX12 或 Vulkan。
2. 渲染器读回 RGBA8，逐帧写入 FFmpeg 标准输入；混音写为临时文件，格式为 48 kHz、双声道、32 位小端浮点 PCM。。以下两个预设直接使用专用 CPU 编码器，不回退 H.264，支持单集与混合批量导出。两者均为 1920×1080、30 fps，默认 AAC 192 kbps。

```powershell
animation-agent.exe export 项目.aaproj 母版.mov 1 auto prores422hq
animation-agent.exe export 项目.aaproj 交付.mp4 1 auto h265_10bit
```

`prores422hq` → prores_ks，HQ，yuv422p10le，MOV；`h265_10bit` → libx265，Main 10，yuv420p10le，hvc1，默认 12 Mbps，MP4。无内置版本需自行提供相应编码器与封装支持。
3. FFmpeg 读取 `rawvideo`/RGBA 与 `f32le` 两路输入，使用 `libx264`、`h264_nvenc`、`h264_qsv` 或 `h264_amf` 编码 H.264，音频用原生 AAC，封装为启用 faststart 的 MP4。自动模式先探测可用硬件编码器，失败后回退 `libx264`；导出目标必须是 `.mp4`。当前不调用 ffprobe 和 ffplay。pro 新增的 `libx265`、`prores_ks` 与 MOV 封装已有高级预设可选。

改定制前使用的系统独立 FFmpeg 为 N-112170-gb61733f61f-20230924，119,527,424 字节（约 114 MiB），构建含 OpenCL 和 Vulkan。该文件只作为体积基线，当前内置版本为 16,183,296 字节。

## 当前自编 profile

三者都是 FFmpeg 8.1（commit `fc652537fd46691a7f29c9dcd2de4aaca45cec6f`）的 Windows x64 静态 EXE，使用 mingw 交叉编译，GPLv3+，不依赖 DLL。共同配置为 `--enable-small --disable-network --disable-avdevice --disable-ffplay --disable-ffprobe --disable-everything`，只启用 `ffmpeg`、rawvideo/pcm_f32le 解码、file/pipe 协议、MP4 复用、AAC 与 scale/format/aresample/aformat/anull/null/trim/atrim 滤镜。

| profile | 追加能力 | EXE 体积 | 构建来源 | 当前状态 |
| --- | --- | --- | --- | --- |
| minimal | 仅 libx264 | 3,843,072 字节（3.67 MiB） | master @ `86e4646`，run 50594384781 | 可构建、可用，未随包发布 |
| gpu | h264_nvenc、h264_qsv、h264_amf、d3d11va | 5,307,904 字节（5.06 MiB） | master @ `319c449`，run 50595245576 | 旧版基准 |
| pro | gpu + libx265（Main10）、prores_ks、mov | 12,653,568 字节（12.07 MiB） | `codex/measure-pro-export` @ `bf16679`，run 50607074255 | 旧版 |
| media | pro + MOV/Matroska 解封装、H.264/HEVC/ProRes/MPEG4/MJPEG/VP8/VP9、RGBA 回读、视频原声解码 | 16,183,296 字节（15.43 MiB） | `codex/video-clip-audio` @ `5f84742`，run 50962614897 | 正式内置 |

CI 对 minimal/gpu/pro 都运行完整 FFmpeg 的 H.264/AAC MP4 冒烟；gpu 与 pro 还核对三个硬件 H.264 编码器已注册。本地 `target/ffmpeg-gpu-50595245576/qsv.mp4` 的编码器标记为 `h264_qsv`，确认 QSV 路径在本机可用。

## 编辑器导出工作流

- 选择内置预设或跟随工程，自定义画质、速度、AAC 码率、画幅及编码器后，在「我的预设」输入名称保存。同名可更新，点名称应用，× 删除。配置保存在 `%LOCALAPPDATA%/AnimationAgent/export-presets.json`，不随工程分享；不缓存硬件探测结果。跟随工程的预设在新工程中重新计算输出尺寸和帧率。
- 画幅预览使用打开弹窗时的当前舞台帧缩略图，不是整集播放。等比补黑保留全画面，居中裁切会舍弃边缘，模糊背景用居中裁切的低分辨率模糊图铺底。输出不改变原工程。
- 「加入本集」或「加入全部分集」记录当时的设置，可换预设重复加入。× 移除未启动项，选择目录后按顺序输出，文件名包含序号、集号和基础预设 ID。队列只在本次导出窗口有效。已有文件不覆盖，单项失败继续下一项，状态栏显示当前任务和最终汇总。左侧「选择保存位置」只导出当前集。

## pro 最近测量（2026-12-20）

相同应用代码、相同 NSIS 固实 LZMA 压缩配置，分别通过 `-FFmpeg` 传入两个版本：gpu 安装包 18,066,972 字节（17.23 MiB），pro 安装包 18,928,860 字节（18.05 MiB），增加 861,888 字节（0.82 MiB，4.77%）。这是测量版的差值，不是后续发行包大小承诺。当前渲染源为 8 位 RGBA，编码为 10 位不增加源精度。

测量使用 `target/pro-50607074255/bin/ffmpeg.exe`。输入为 8 帧 1920×1080、30 fps 的纯色画面，音频为 AAC LC、48 kHz 双声道，时长 0.266667 秒：

| 产物 | 视频 | 封装 | 体积 |
| --- | --- | --- | --- |
| `master.mov` | prores_ks，ProRes HQ，yuv422p10le | MOV（`qt  `） | 190,692 字节（186.22 KiB） |
| `hevc.mp4` | libx265，HEVC Main 10，yuv420p10le | MP4（`hvc1`） | 5,647 字节（5.51 KiB） |

同一测试中 HEVC Main10 MP4 比 ProRes HQ MOV 小约 33.8 倍（相差 185,045 字节）。pro 可执行文件本身比 gpu 大 7,345,664 字节（约 7.01 MiB，2.38 倍）。

验证结果：两份产物均被系统完整 FFmpeg 无错解码音视频，帧数同为 8，解码音频 PCM 的 MD5 相同；纯色帧使两者解码画面 SSIM 为 1.000000。因此这组数字只验证 pro 的编码/封装链路和文件开销，不能作为真实内容的码率、画质或 ProRes/HEVC 效率结论。pro 构建的 CI run 50607074255 为 success，已通过硬件编码器注册与 H.264/AAC MP4 冒烟。

## 许可证与构建分支

旧版构建配方在 fork `IAFEnvoy/FFmpeg-Builds` 的 [workflow](https://github.com/IAFEnvoy/FFmpeg-Builds/blob/bf16679e149f9876c023b9f438eee34c5943aaf6/.github/workflows/build.yml) 中，可在 minimal/gpu/pro/full 与 8.1/9.0/master 之间选择。

- 当前 media 的完整依赖版本见 [versions.txt](../packaging/windows/ffmpeg/versions.txt)。
- minimal/gpu 由 `master` 分支构建：minimal 使用 `86e4646`（run 50594384781），gpu 使用 `319c449`（run 50595245576）；两者从 FFmpeg `release/8.1` 取源码。
- pro 由 `codex/measure-pro-export` 分支的 `bf16679` 构建（run 50607074255），增加 x265 `217c4f9b88a06513afb7ea44d55b832d6618f80c`；该分支尚未合入 master。
- 三个 profile 的 configure 均含 `--enable-gpl --enable-version3`，二进制自报 `FFMPEG_LICENSE "GPL version 3 or later"`，随附 `COPYING.GPLv3`。libx264 与 libx265 同为 GPL；对外分发时需同时提供对应源码和构建配方（含补丁与依赖版本）。当前完整包随附 `licenses/ffmpeg-build.txt` 和 `licenses/FFmpeg-LICENSE-GPL-3.0-or-later.txt`（合并版本许可声明和完整 GPL 正文）。

## 当前模块与后续候选

当前统一保留 ffmpeg CLI、file/pipe 协议、rawvideo/pcm_f32le 解码、libx264/AAC、MP4 及基础滤镜；gpu 追加硬件 H.264 编码，pro 追加 libx265、prores_ks 与 MOV 复用。网络协议、采集设备、播放器、ffprobe/ffplay、OpenCL/Vulkan 滤镜和未使用的外部库均不在这些精简构建中。

media 构建已支持[视频导入](ext05-video-assets.md)，支持常规音轨解码，不含 AV1、PNG 视频，输入输出协议均仅限 file、pipe。[手动构建与许可](ffmpeg-media.md)。

## 发布与回归要求

- 修改内置 FFmpeg 时，先固定新二进制 SHA-256，记录 profile、源码 commit、配方分支、依赖版本和许可证，再更新 `build.ps1` 校验与 `versions.txt`。
- 用相同工程对比 minimal/gpu/pro 的冷启动、峰值内存、吞吐和输出质量；真实内容测量前不要用上面的纯色样片估算码率。
- 完整包与无内置包都要在干净环境冒烟；确认缺失编码器、写盘失败和取消时不留下错误成品。
- 复现 pro 必须指定上述构建提交或分支；master 目前不包含 pro 配方。
- 回滚时恢复上一版已验证的独立 EXE 和对应的 SHA-256。

当前发布操作见 [Windows 双版本打包说明](../packaging/windows/README.md)。
