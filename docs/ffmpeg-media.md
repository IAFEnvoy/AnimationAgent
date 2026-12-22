# FFmpeg media 构建与分发检查

## 许可边界

主项目 `Cargo.toml` 声明 AGPL-3.0-only。定制 FFmpeg 是独立的命令行程序，主程序以文件和管道交换数据，不静态或动态链接 libav*。两者分别标注许可，不把 FFmpeg 标为主程序的 AGPL，也不因分成进程而省略随包分发义务。

- FFmpeg 源码 [LICENSE.md](https://github.com/FFmpeg/FFmpeg/blob/fc652537fd46691a7f29c9dcd2de4aaca45cec6f/LICENSE.md)：本配方启用 `--enable-gpl --enable-version3`，含 libx264、libx265，按 GPL-3.0-or-later 分发，不是 LGPL。不得打开 `--enable-nonfree`。
- [libvpx](https://github.com/webmproject/libvpx/tree/7e000a41a7727d5b9477dbbe5727431560d6a16c)：BSD-3-Clause，保留版权声明、条件和免责声明，并附带 PATENTS。只引入 VP8/VP9 解码，不引入其编码器。
- Intel libvpl、AMD AMF 和 NVIDIA 编码头保留各自许可与版权声明。构建不捆绑显卡驱动。开源许可不等同于所有地区的编解码专利授权，商业发布另行核对。

## 发布操作

1. 从 `IAFEnvoy/FFmpeg-Builds` 的 `codex/video-clip-audio` 分支使用 `workflow_dispatch`，选择 `media`、`8.1`。分支未合入默认分支时使用 `gh workflow run build.yml -R IAFEnvoy/FFmpeg-Builds --ref codex/video-clip-audio -f version=8.1 -f profile=media`。
2. 下载同一 run 的二进制和 `media-sources`，核对各自 SHA256SUMS、依赖提交和配方。配方包含 oneVPL 的构建时补丁。检查 FFmpeg、x264、x265、vpx、nv、amf、vpl 与构建脚本齐全，并复核可重建性。不要只给上游首页或会过期的 Actions artifact。
3. 从仓库根目录运行 `pwsh -File packaging/windows/check-media.ps1 -Exe <候选exe> -CoreTests <Release版aa_core测试exe>`。验证网络禁用、file/pipe 白名单、许可、硬件编码注册、三种软件编码回读及透明视频样本。硬件注册不代表当前设备能编码。
4. 更新二进制、固定哈希、版本、许可文本及关联文档。正式发布时在下载页同时提供对应源码包、校验值和明确获取链接，确保与安装包同等可达；按 [GPLv3 第 6 条](https://www.gnu.org/licenses/gpl-3.0.html#section6) 核实具体分发方式。未完成前 PK01 不关闭。

## 视频原声构建

8.1 media 追加 AAC/LATM、MP3、Opus、Vorbis、FLAC、ALAC、AC-3/E-AC-3 和多位宽 PCM 解码，以及 f32le/WAV 输出。`check-media.ps1` 检查音频模块并实解 AAC、Opus；`python -X utf8 tools/video-clip-smoke.py` 使用系统完整版生成和检查样片，隔离应用的 PATH 验证内置版插播导出。发布前运行 `python -X utf8 packaging/windows/check-sources.py <media-sources.zip>` 校验对应源码。

## PK01 对应源码核验

[云端核验 50984026188](https://github.com/IAFEnvoy/FFmpeg-Builds/actions/runs/50984026188) 对原构建 50962614897 的完整源码 ZIP（744291494 字节，SHA-256 `c0a878a95aa1f61006111330594785d3e6f369b356466d81f5dd5f1a1eb35b2c`）和 EXE（`2d8f4c580491f40599f96d851179af8b43dc2b492351efccaaaaf602ce4f51aa`）执行检查，七项依赖及构建配方的归档、提交和脚本均通过。Actions 附件会过期，公开分发前仍须提供长期可用的对应源码链接。
