# AnimationAgent 本地 AI 模型中心 · 可行性研究（非已上线功能）

## 决策

把“下载仓库”“安装能力”“加载会话”分开。用户选中文配音、字幕对齐或表演驱动，应用推荐已验证的模型包；高级用户输入 HF ID 时只检查文件、架构、许可证和匹配的适配器。未知仓库可以查看，不自动执行其中的 Python、pickle、安装脚本或 DLL。模型可共用，项目只记录配方和生成资产，未安装模型仍能播放和导出。

## 后端与部署

后续套件拆分、离线安装与 CI 发布以[独立推理运行时设计稿](ai-runtimes.md)为准。云端 JSON 分发方式尚未确定。

- Rust 侧选 `ort`，先 CPU，后按需装 DirectML / OpenVINO / CUDA 独立运行包。固定 crate 与 ORT API / DLL 版本，禁用隐式下载，按绝对路径加载。Intel Arc 140T 先比 DirectML 和 CPU，再决定是否值得分发 OpenVINO。不要把 QSV 可用当作 AI 加速证据。每模型做真实输入探测、首帧/稳态计时、CPU 回落与输出比对。共享内存不能按 16 GB 独显推荐。DirectML 采用顺序执行、关闭 memory pattern。
- `candle-core` 适合有明确 Rust 网络实现的模型；Safetensors 只有参数，没有完整的前处理和生成逻辑。当前索引的主要 GPU feature 是 CUDA、Metal，不适合把本机 Intel 作为首发 GPU 目标。`sherpa-onnx` 可拿来对照 VITS 中文前端和语音识别，注意 native 依赖与 ORT 重复；GGUF 不等于 llama.cpp 已支持该音频架构。
- 独立隐藏的 infer.exe 按需启动，共用现有后台任务界面。用管道发带版本的任务、进度、取消与错误，音视频通过受限临时目录交换。首版一次一个任务，批量配音复用 session，空闲两分钟退出；超时强制终止子进程，保持编辑器可用。大视频模型另设可选 ComfyUI 工作流，不随主安装包分发 Python 或 CUDA。
- 官方索引核查入口：https://index.crates.io/3/o/ort 、https://index.crates.io/ca/nd/candle-core 、https://index.crates.io/hf/-h/hf-hub 、https://index.crates.io/sh/er/sherpa-onnx 。本次读取的末条版本分别为 2.0.0-rc.15、0.11.1、1.0.0、2.0.4，非已编译依赖。执行提供程序见 https://onnxruntime.ai/docs/execution-providers/DirectML-ExecutionProvider.html 。

## 下载、状态和权限

- 清单字段：包 ID、能力、适配器版本、repo、完整 commit、文件相对路径/大小/SHA256、依赖包、语言、许可及来源、受限状态、测试硬件与内存峰值。详见 hub-snapshot.json 的候选元数据；该文件不是可信安装清单。源为 https://huggingface.co/{id}/tree/{revision} ，repo_bytes 是所有文件之和，包含重复精度和样例，不代表安装大小或显存。许可证标签不是完整授权结论，需核查基座、数据、音色及第三方转换。
- 优先验证 hf-hub Rust SDK 的缓存和 Xet 兼容；进度、取消及恢复不满足时用已有 reqwest 流式下载固定 revision 的文件。先检查空间和冲突，写 .part，续传校验 206 和 Content-Range，返回 200 则重下；校验后原子发布。跨域重定向不转发认证，HF 只读令牌存 Windows 凭据库，受限模型提示先到网页申请。拒绝目录穿越和链接逃逸。支持已有缓存与离线导入。删除前显示共享引用，不能删项目音频。
- UI：文件 → 设置 → 模型与服务，推荐 / 已安装 / 下载队列。卡片显示中文支持、功能、实际下载量、硬件验证结果、许可、试听。状态区分未安装、校验中、已安装、加载中、已加载、运行中和失败。Agent 可查询、调用已授权能力；下载大文件、克隆音色和外发音频需确认。无后台自动联网，无隐式云回退。

## 已接入：本地人像抠图

文件 → 设置 → 模型与服务 → 右侧搜索 MODNet。可在线下载 `Xenova/modnet` 的 `onnx/model.onnx`，或选择直接包含 `model.onnx` 的文件夹。版本、大小和 SHA-256 固定在 `crates/app/data/models.json`；安装包不带权重。点击「选择图片抠图」并指定新的 PNG 路径，不覆盖原图。通过原有素材导入流程放入场景。

`infer.exe` 独立 CPU 推理，接受 PNG/JPEG/WebP。保持比例缩放到 32 的倍数，短边目标 512，长边上限 1024；蒙版恢复到原图尺寸并与原透明度相乘。属于人像前景提取，不是逐对象选择器，手持物、运动器材等可能一并保留。输入限制单边 12000、总计 3200 万像素。

录音与逐字对齐的当前实现见 [转写与逐字时间戳](ai-api.md#逐字时间戳)。已对齐结果随片段 `ttsConfig` 保存，不额外依赖外部 JSON。下面的 Qwen3-ForcedAligner 仍是后续方案。

## 路线与模型筛选

1. P0：`csukuangfj/vits-zh-aishell3` INT8 做下载与 CPU 冒烟，并非精品配音。`n4ze3m/tiny-voca` 是英语双音色，可做英文选装。`gradium/phonon-voices` 为音色嵌入，不能单独运行；`gradium/phonon-40m-multilingual` 受限、非商用，非中文首选。
2. P1：中文角色预设先测 Qwen3-TTS 0.6B CustomVoice，再对比 1.7B；授权复刻用 Base。`onnx-community/Qwen3-TTS-12Hz-0.6B-Base` 的 cpu_int4 子目录约 1.616 GB，整仓约 22.77 GB。参考其 STATUS.md，需要多个图、分词器、参考音频编码、采样、缓存与解码；需对照原版验证中文发音和克隆质量。Audio8 Preview 已重定向到 Edge0、许可 other；Realistic-Air 与 ZONOS3-Mini 暂列外部实验，不按活跃参数估预算。
3. P1：Qwen3-ForcedAligner 用已有文本和 WAV 对齐，先验证中文、数字、混排与长句；Noir-Lime 的 INT8 卡标 en，不能假定中文无损。时间写 sidecar，绑定音频和文本摘要，优先级手动 > 对齐 > 停顿 > 估时。不改动作 slots。无台词的录音先做 ASR，不能由对齐器直接转写。
4. P2：BonFrame-JoyVASA-ONNX 是 16 kHz 音频到运动系数，不含绘脸。验证系数到嘴型/头部关键帧的映射、静音归零和平滑，独立可撤销轨道，无法映射回退现有 aaLipKeys。Wav2Lip 原始仓库限制非商用（https://github.com/Rudrabha/Wav2Lip），LatentSync 改已有视频，不适合替换可编辑元件。
5. P3：EchoMimicV2、Kandinsky S2V Lite/Pro、OmniAvatar、Wan S2V、echoVid 做外部镜头生成；AnimateDiff、MotionCtrl 属于依赖基底的运动模块。只导入渲染素材，不声称可还原图层。OmniAvatar 仓库约 1.24 GB 并非完整 14B 模型。未验证具体量化包的显存门槛。未指定版本的分支与镜像不进入默认目录。

## 接入现有工程

在 crates/app/src/engine/media.rs 的 synthesize 分离请求与结果写回。不要把模型 ID 塞进 u32 voiceId。人物及旁白保存 provider、包 ID、revision、speaker、速度、参考素材引用；每条任务按片段 ID 和原文版本匹配，防止合成期间编辑导致错位。保留旧 endpoint。复用 write_asset → record_timing → commit_media，得到时长、口型和字幕。推理失败不覆盖已有资产；重新生成展示差异，手动字幕保留。

## 已复现实验

在项目根目录运行：
```
hf download csukuangfj/vits-zh-aishell3 vits-aishell3.int8.onnx lexicon.txt tokens.txt --revision ae95e353daa4b3fa413d5ec298532a1ae37300cc --local-dir target/ai-probe
python -X utf8 research/local-ai/probe.py
```
Python ORT 1.28 CPU，4 线程，加载 1.396 s，首条 2.764 s，后 5 次中位 2.766 s，音频 5.952–6.912 s。固定句子但时长采样有随机性，需按最终 WAV 对齐。模型元数据 174 个说话人、8 kHz。仅做逐字词表输入、波形非静音与有限值检查；未做听评、多音字、数字规范化、GPU 或 Rust 性能验证。并行尝试普通 HTTP 35 秒超时，HF CLI 成功，下载需允许重试。验收应再测断网续传、损坏恢复、进程释放、批量错序、无模型重开项目和打包后离线运行。

## 首期交付约束
主程序持有 JSON 推荐目录（1–5 星）、固定版本与逐文件 SHA256。支持从文件夹补齐离线文件，错误文件不得覆盖可用版本。安装包只含代码、目录和 CPU 运行库，不含模型。独立 infer.exe 仅本地 CPU 推理，不联网。首期按请求退出释放资源，后续再优化连续生成。候选与已适配必须分别标注。

## 服务提供方与扩展边界
统一任务入口按 provider 分为 LocalCpu、已有远程配音服务和预留的 ThirdPartyApi。第三方适配器未来按服务商声明能力、计价单位、鉴权引用与超时；密钥不进入模型目录、项目、日志或子进程。发起付费请求前展示服务商、外发内容和费用估计并确认；离线失败绝不自动转云。模型目录推荐星级为产品适用度，不是速度实测，候选模型不得伪装成可运行。

## 首期使用与验收
文件 → 设置 → 模型与服务 → VITS 中文 AISHELL-3。下载或从文件夹导入 lexicon.txt、tokens.txt、vits-aishell3.int8.onnx。可分次导入；已通过校验的文件跳过，失败的单文件下次从头下载。也可以展开路径手工复制到 `%LOCALAPPDATA%/AnimationAgent/AI/models/{repo}/{revision}` 并校验。选择使用本地配音后，在当前会话用统一音色 0–173 合成；重启恢复原 HTTP 设置。首版 8 kHz，单条最多 300 字，不支持的字符请改写为中文。批量共用一个进程与会话。第三方 API 仅预留并拒绝实际发送。

可编辑程序旁的 models.json，重启读取；开发版缺省取 crates/app/data/models.json。repo、revision、name、category、license、stars、adapter、files 为必填。preview 仅展示；vits-zh 要求与当前图签名、固定三个文件名、词典格式、说话人范围和采样率一致。新架构必须实现适配器。推荐度不代表已完成适配。

构建后可设置 AA_TEST_VITS 为外部模型文件夹运行 `cargo test --release --locked -p animation-agent --lib real_cpu_batch -- --ignored`。在线小文件校验用 `cargo test --release --locked -p animation-agent --lib download_missing_dictionary -- --ignored`。
