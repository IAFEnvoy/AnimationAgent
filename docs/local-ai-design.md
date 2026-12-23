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

文件 → 设置 → 模型与服务 → 右侧搜索 MODNet。可在线下载 `Xenova/modnet` 的 `onnx/model.onnx`，或选择直接包含 `model.onnx` 的文件夹。版本、大小和 SHA-256 固定在 `crates/app/data/models.json`；安装包不带权重。在「智能抠图」中绑定模型并保存，再到素材面板点击「图片抠图 · 加入队列」，指定新的 PNG 路径。底栏「AI 队列 → 开始处理」后执行，不覆盖原图。通过原有素材导入流程放入场景。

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
主程序持有 JSON 推荐目录（1–5 星）、固定版本与逐文件 SHA256。支持从文件夹补齐离线文件，错误文件不得覆盖可用版本。安装包只含代码、目录和 CPU 运行库，不含模型。独立 infer.exe 仅本地 CPU 推理，不联网。单进程串行执行，默认空闲 60 秒释放。候选与已适配必须分别标注。

## 服务提供方与扩展边界
统一任务入口按 provider 分为 LocalCpu、已有远程配音服务和预留的 ThirdPartyApi。第三方适配器未来按服务商声明能力、计价单位、鉴权引用与超时；密钥不进入模型目录、项目、日志或子进程。发起付费请求前展示服务商、外发内容和费用估计并确认；离线失败绝不自动转云。模型目录推荐星级为产品适用度，不是速度实测，候选模型不得伪装成可运行。

## 首期使用与验收
文件 → 设置 → 模型与服务 → VITS 中文 AISHELL-3。下载或从文件夹导入 lexicon.txt、tokens.txt、vits-aishell3.int8.onnx。可分次导入；已通过校验的文件跳过，未完成的 .part 文件支持 HTTP Range 续传；服务器返回 200 时从头下载，206 校验 Content-Range，完整文件必须通过 SHA-256 后才发布。也可以展开路径手工复制到 `%LOCALAPPDATA%/AnimationAgent/AI/models/{repo}/{revision}` 并校验。选择使用本地配音后，可选音色 0–173；保存默认设置后跨会话生效。首版 8 kHz，单条最多 300 字，不支持的字符请改写为中文。批量共用一个进程与会话。第三方 API 另见 [API 文档](ai-api.md)。

可编辑程序旁的 models.json，重启读取；开发版缺省取 crates/app/data/models.json。repo、revision、name、category、license、stars、adapter、files 为必填。preview 仅展示；vits-zh 要求与当前图签名、固定三个文件名、词典格式、说话人范围和采样率一致。新架构必须实现适配器。推荐度不代表已完成适配。

构建后可设置 AA_TEST_VITS 为外部模型文件夹运行 `cargo test --release --locked -p animation-agent --lib real_cpu_batch -- --ignored`。在线小文件校验用 `cargo test --release --locked -p animation-agent --lib download_missing_dictionary -- --ignored`。

## 本地增强适配器与验证

使用方法见[内置帮助](../packaging/windows/help/08-services.md)。新增权重的版本及 SHA-256 见 [models.json](../crates/app/data/models.json)，不随程序分发。CPU 工作进程用本地临时文件交换音频、逐字 JSON 和图像，不在 RPC 行中携带二进制。队列只保存模型标识、版本、输入路径及可选参考文本；执行时检查绑定、安装文件与哈希。

- `wav2vec`：16 kHz 单声道，约 15 秒分块；无参考文本时贪心 CTC 解码，有参考文本时按空白、重复字约束做 Viterbi 回溯。字幕显示向相邻空白适量延展，不跨过相邻字中点。不是音素边界标注；分块处、错稿与噪声会影响结果。
- `gtcrn`：16 kHz，512 点平方根 Hann 窗，步长 256，状态仅在同一任务内传递。`kim`：44.1 kHz 双声道，7680 点 Hann 窗、步长 1024，256 帧分块，两端各留 8 帧上下文。输出人声，残差作伴奏。致谢 UVR 开发者 Anjok07、aufr33、KimberleyJensen 以及 MDX-Net 的 kuielab / Woosung Choi。权重授权需另行确认。
- `anime4x`：128 像素分块，边缘保留 12 像素上下文，RGB 与透明度分开处理。`melo`：词典最长匹配、音素与声调并行输入，单音色、44.1 kHz。

构建 `aa_infer` 后，将 `AA_LOCAL_FIXTURES` 指向包含 `speech.wav`（内容“你好，中国。”）、`in.png` 和按适配器命名的权重子目录的文件夹，执行 `cargo test --release --locked -p animation-agent --lib real_local_jobs -- --ignored --nocapture`。这是接口、时间戳和尺寸验证，不代替听评与人工标注误差测试。

## 姿态采样

`pose` 使用 MoveNet 单人模型，主程序将视频按 100 ms 采样、等比缩放并补黑至 192×192，临时 RGB 文件交给 CPU infer。模型输入为 int32 NHWC，输出转为 17 组归一化 x/y/置信度。主程序将连续有效点按 0.65 新值权重平滑，低于 0.32 标记不可用；不足 4 个可用点标为疑似丢帧。旋转轨道按首个有效骨段方向归零、跨 ±π 展开。整套模式按分件名称/别名唯一匹配 11 个部位，沿实际 parentId 链减去最近已映射祖先的角位移，按祖先镜像方向修正符号。低置信或过短骨段保持前值。只做二维旋转；非等比缩放和斜切为近似，不含根位移、多人跟踪和深度估计。真人效果待有视频后验收。用 `AA_POSE_DIR` 指向包含 model.onnx 的目录，将媒体版 FFmpeg 放入 PATH，执行 `cargo test --release --locked -p animation-agent --lib real_pose_video -- --ignored` 验证解码与真实推理协议。


## AI10 视频补帧

`edgetools/rife` 的 `rife49.onnx` 按目录固定版本和 SHA-256，安装为 `model.onnx`。主程序通过 FFmpeg 读取 RGB24，按有理帧率累积相位。切镜以平均像素差判定，切镜、尾帧、原始采样点不请求模型。CPU infer 按 RPC `rife` 读取宽高 u32、相位 f32（小端）和相邻两帧，复制右下边缘补齐到 32 的倍数，按 CHW 推理后裁回 RGB24。输出 MP4 不含模型数据。`AA_RIFE_DIR` 指向含 `model.onnx` 的目录，配置 FFmpeg 后可执行 `cargo test --release -p animation-agent --lib desktop::interpolate -- --ignored --test-threads=1`。不支持透明输出；切镜保护为启发式，非语义识别。
