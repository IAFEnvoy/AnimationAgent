# 离线生产回归：《云圃信号》

对应 `TODO.md` 第 3 批（QA01、QA06、QA09 的离线子集）。[生成和验收脚本](../tools/production-smoke.py)自绘芽芽、砾砾的两套造型和嘴部图层，生成中文对白、旁白、测试音与红蓝信号短片。无需下载工程、用户素材、模型或 API 密钥。

## 复现

在 Windows 仓库根目录运行。需要 Python 3.10+、Pillow、中文字体、现有 Release 和两种 FFmpeg：测试侧完整版本须支持 lavfi、libx264、AAC、rawvideo 与 f32le；应用侧使用随包版本。离线运行前备好依赖，脚本不会安装依赖或执行 Cargo。

```powershell
python tools/production-smoke.py
# 保留样例和结果；目录必须不存在，重复执行请换目录
python tools/production-smoke.py --out "$env:TEMP/production-$([guid]::NewGuid())"
```

默认从 `target/release` 复制 `animation-agent.exe` 及 `aa_audio`、`aa_import`、`aa_project`、`aa_typography`、`aa_agent` 五个 DLL；应用侧编码器默认取 `packaging/windows/ffmpeg/ffmpeg.exe`。可用 `--release <目录> --encoder <随包程序> --ffmpeg <完整程序>` 覆盖。测试侧调用完整 FFmpeg 制作输入与独立解码，应用子进程清空 PATH，使用暂存的 `runtime/tools/ffmpeg.exe`。不指定 `--out` 时自动清理临时目录。

## 实际路径与断言

额外检查两集成片第 12 帧与第 37 帧，只有后者应出现「种子」或「种进」的洋红色强调字。样例设置为 125% 字号与轻跳。

1. CLI `new` 建立空白 `.anime`，脚本填入两个人物、四个组合模型和场景模板，另用 `pack` 保存 `模板.aaproj`。从模板 JSON 复制布景并生成两集，转成原生工程。没有调用欢迎页个人库模板按钮。
2. 每条语音用 48 kHz 单声道 WAV 代替，前后各静音 200 ms，中间 600 ms 为可辨频率。真实 `audio-info` 必须检出 `[200,800)`，脚本据此写入 `aaLipKeys`。五条中四条保存相对路径的 `.timing.json`，第一条不带旁文件，覆盖重开时分析路径。
3. 通过 `mcp-editor` stdio 读取工程和场景版本，调用 `apply_character_model`。第一集两人使用雾中造型，第二集先上场再逐人切到雨后造型。检查切换后的实例 ID、对白文字和人物绑定，解包后再用新进程复查。
4. `share` 不传基包。核对 `.aapack` 内独立条目的 SHA-256：五张 PNG、五条 WAV、四份分析旁文件、一段 MP4 均须存在，未引用的 `private.txt` 不应成为媒体条目。将整个制作目录（含源库、模板、工程及制作侧缓存）改名，切换工作目录、用户资料和临时目录，`extract` 到不存在的新目录。对解出的 `project.aaproj` 分别执行 `export … 1 cpu` 和 `export … 2 cpu`。
5. 从导出的 MP4 解码 RGB 和 PCM，不以进程成功替代内容校验。320×180、25 fps，以下帧号从 0 开始：

| 集 | 对白与旁白（每条 1 秒） | 插播帧 | 总帧数 |
| --- | --- | --- | --- |
| 寻灯 | 芽芽 400 Hz → 砾砾 600 Hz | 50–59 红、60–69 蓝，1200 Hz 原声 | 70 |
| 播光 | 砾砾 1000 Hz → 芽芽 800 Hz → 旁白 1400 Hz | 75–84 红、85–94 蓝，静音 | 95 |

逐条检查相对帧 4、5、19、20 的字幕亮像素与对白双方嘴部颜色，比较换句前后字形掩码；旁白中段两人应闭口。另查两阶段体色、各段插播首尾帧、插播起点字幕消失。音轨按每条起点后 50、250、650、850 ms 取 100 ms 窗口，检查静音 RMS 或有声 RMS 与正向过零频率（容差 20 Hz）；插播另取两个窗口。字形像素数因字体和编码器而异，不要求 MP4 或工程逐字节相同。

## 产物与边界

成功输出两条 `EP` 记录和 `PASS`，出错返回非零。保留模式下可用 `云圃.aapack` 复验分享，或打开 `接收/独立工程/project.aaproj`、查看 `接收/episode-{1,2}.mp4`。`已移走/` 是制作侧，`runtime/` 是本机运行时副本，不要把整个输出目录作为样例分发。

现有 Windows Release 已实测两集通过。这里的库是脚本生成的相对路径素材目录，不是个人库迁移测试；干净目录不是干净虚拟机。脚本不访问云服务，也不强制操作系统断网。测试音不是真人录音或 TTS，字幕检查不是 OCR，未引用文件检查不是密钥审计。未覆盖欢迎页 GUI、真实授权分件、Agent 生成、剧本工作台导入、单条重配与批量跳过、云端取消及回退、多 DPI 或安装包升级；不能据此勾完三项 QA。
