# EXT05 视频素材：解码与验证

视频作为道具或背景引用原文件，不转 PNG 序列，不播放素材内的音轨。支持 MP4、M4V、MOV、WebM、MKV；具体编解码器由本机 FFmpeg 构建决定。播放以 30 Hz 采样，支持拖动、倒退、循环和停末帧；非循环素材在结束后保留末帧。普通播放预览使用渲染线程，导出复用同一解码路径。

每个渲染器的历史视频纹理最多 48 张 / 96 MiB（先达到者为准），最多保持 2 个解码进程；顺播读取同一进程，远距离或倒退缓存未命中时从关键帧重新解码。原始尺寸限制为 8192 px 边长、32 Mi 像素；解码输出最多 4096 px 边长、4096 × 2160 像素。当同一画面需同时持有过多大尺寸视频纹理时，显示明确警告，而不是额外扩大缓存。

## FFmpeg 运行要求

沿用程序旁 `tools/ffmpeg.exe` 优先、再查 `PATH` 的规则。当前 [8.1 media](ffmpeg-media.md) 可直接解码 H.264、HEVC、ProRes、MPEG-4 Part 2、MJPEG 及 VP8/VP9。内置 MOV 和 Matroska 解封装、旋转、补帧、帧率转换和 RGBA 输出。不要求安装 FFprobe。AV1 等未内置编码仍可尝试 PATH 中的 FFmpeg。

## Alpha 验证

用实际 RGBA 输出验证，不能只看容器标记或 `rgba` 输出格式。测试样片包含全透明、半透明、不透明三个区域，并比对连续播放与随机 seek 的像素：

| 样片 | 实测 |
| --- | --- |
| H.264 MP4 / M4V | 输出像素 Alpha 全为 255 |
| ProRes 4444 MOV | 保留三档 Alpha |
| VP8 WebM / VP9 WebM 和 MKV | 指定 `libvpx` / `libvpx-vp9` 后保留三档 Alpha；本机 native VP8/VP9 路径不能替代 |

`probe().has_alpha` 只报告首帧**测到**的非不透明像素；首帧全不透明不代表后续帧不透明。没有验证 HEVC 等其他透明编码的兼容性。

有完整 FFmpeg 的本机可运行定向测试（`AA_EXT05_BUNDLED` 可省略）：

```powershell
$env:AA_EXT05_FFMPEG = (Get-Command ffmpeg).Source
$env:AA_EXT05_BUNDLED = (Resolve-Path packaging/windows/ffmpeg/ffmpeg.exe).Path
cargo test -p animation-agent --lib actual_alpha_and_seeking_with_ffmpeg -- --ignored
cargo test -p animation-agent --lib video_renderer_composes_transparency_and_rewinds -- --ignored
```
