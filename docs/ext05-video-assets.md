# EXT05 视频素材：解码与验证

视频作为道具或背景引用原文件，不转 PNG 序列，原声按实例开启。支持 MP4、M4V、MOV、WebM、MKV；具体编解码器由本机 FFmpeg 构建决定。播放以 30 Hz 采样，支持拖动、倒退、循环和停末帧；新片段可选结束后隐藏、停末帧或循环，旧工程未设置片段时保持原播放方式及静音。普通播放预览使用渲染线程，导出复用同一解码路径。

每个渲染器的历史视频纹理最多 48 张 / 96 MiB（先达到者为准），最多保持 2 个解码进程；顺播读取同一进程，远距离或倒退缓存未命中时从关键帧重新解码。原始尺寸限制为 8192 px 边长、32 Mi 像素；解码输出最多 4096 px 边长、4096 × 2160 像素。当同一画面需同时持有过多大尺寸视频纹理时，显示明确警告，而不是额外扩大缓存。

## 视频剪辑与广告插播

1. 在「文件 → 导入动画 / 视频 / 分层素材」中单选一个视频，勾选「独立插播」。也可以通过素材库的「插入视频」选择独立场景、画中画、背景或道具。独立场景放在当前场景之后，默认保留原声，后续场景顺延；其他方式默认静音。
2. 选中视频，在「属性 → 内容」设置源入点、出点、场景内开始时间及倍率（0.25–4 倍）。例如截取第 5 到 15 秒并设为 2 倍速，实际占用 5 秒。用变换调整位置和缩放，四边裁剪只影响显示，不改原文件。
3. 在时间轴拖动片段或两端调整位置和范围，在播放头处分割。启用原声后可调整音量、淡入淡出或分离成独立音轨。分离后画面静音，音轨仍引用原视频。变速会改变音调，停末帧不会持续发声。
4. 在插播场景的「插播设置」中单独控制字幕、水印、进度条和背景音乐。背景音乐默认静音，播放时间仍向前推进，不是暂停。

场景时长取剧本与所有片段结束时间的最大值，循环和停帧只覆盖剩余时间。原声使用第一条音轨，优先使用内置 FFmpeg，解码失败时尝试音频 DLL。单段解码 PCM 上限 512 MiB，长视频建议先选短区间。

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
