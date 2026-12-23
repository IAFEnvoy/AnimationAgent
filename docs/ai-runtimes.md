# AI 推理运行时：独立构建与分发设计

状态：标准包使用 CPU，可选 DirectML 包已跑通 MODNet 混合推理，模型下载和 API 服务见[模型中心](local-ai-design.md)。本设计不要求先建云端目录服务。

## 分发边界

- 安装版和便携版只带 Standard：`infer.exe`、最小 ONNX Runtime CPU 依赖、运行时描述和许可证，不附模型。断网可启动，已安装的 VITS、MODNet 不需重新下载。标准包以覆盖大多数**已适配**模型为目标，不承诺通用加载 Hugging Face 仓库。
- 每个可选后端独立发布 ZIP，内含自己的 EXE、必要 DLL、`runtime.json`、文件校验清单和第三方声明。独立 EXE 指进程独立，不把数 GB DLL 做成每次启动自解压的单文件。不同包不覆盖主程序 DLL，不修改系统 PATH。
- 标准包随软件维护；选装包默认放在 `%LOCALAPPDATA%/AnimationAgent/runtimes/<id>/<version>/`，允许自定义根目录。版本并存，切换前探测，任务运行中不替换文件；卸载运行时不删除模型、工程或其他后端。
- 主程序管理模型、运行时、设备选择、任务、进度和取消。子进程只做本地推理，不下载模型，不接收云端 API Key。付费服务是用户独立选择，绝不是本地失败后的自动回退目标。

## 套件与代码边界

| 套件 | 目标 | 交付条件 |
|---|---|---|
| Standard | CPU，默认保底 | 旧模型和任务回归、无额外工具链离线启动 |
| DirectML | Windows 通用 GPU，首个选装验证包 | 真实设备运行并核对算子回落、输出和耗时 |
| OpenVINO | Intel CPU、GPU、NPU 分开探测 | 先 CPU/GPU；NPU 从固定输入 MODNet 变体开始，校验补边还原和蒙版质量 |
| CUDA Lite / Full | NVIDIA GPU | Lite 检查已有依赖；Full 仅带允许再分发且版本匹配的组件，按需分卷 |
| TensorRT、WinML、其他 NPU | 候选 | 先评估硬件覆盖、驱动、编译缓存、授权和维护成本，不默认构建 |

建议按需抽取 `infer-api`（协议 DTO）、`infer-core`（适配器与前后处理）、`infer-ort`（ORT 设备配置），`infer` 入口按 Cargo feature 分别构建。其他框架可独立实现协议，不要求依赖 ORT。主程序不链接各厂商 SDK。

## 本地发现与任务协议

`runtime.json` 仅描述本地包。下例是拟议字段，不是云端索引或当前接口：

```json
{
  "schemaVersion": 1,
  "id": "directml",
  "version": "0.1.0",
  "protocol": 1,
  "platform": "windows-x64",
  "executable": "infer-directml.exe",
  "providers": ["directml"],
  "formats": ["onnx"],
  "adapters": ["modnet"]
}
```

主程序版本、包版本、模型版本分开管理。先校验包来源、文件和平台，再用 `hello` 协商协议；声明只是候选能力，与 `devices`、`capabilities` 的实际结果取交集。未知协议隔离并提示升级，不影响 CPU。保留旧 CPU 调用兼容层直到迁移验收。

沿用子进程管道，拟用逐行 JSON 和请求 ID 区分任务，标准错误只记诊断。`probe` 验证具体模型，`benchmark` 计时，`run` 执行，`cancel`、`unload`、`shutdown` 管理生命周期。加载、编译、推理分阶段回报，未知进度不编造百分比；每个请求只有一个终态。大文件通过任务临时目录交换，取消或超时后清理未完成输出，失联可终止子进程。

## 模型与设备选择

模型目录保留现有下载、星级、版本和逐文件哈希；变体另记格式、精度、形状约束、预处理和候选后端。未声明变体的旧条目沿用原 CPU 路径。不能从 `.onnx`、INT8、显卡型号或视频编码能力推断 NPU 可用。

1. 按单模型覆盖、全局策略、已安装变体筛选，区分未安装、硬件不支持、待验证、验证通过、部分回落和失败。
2. 用代表性输入检查输出与实际执行设备。记录冷加载、首次编译、稳态耗时和资源释放；以模型摘要、运行时版本、设备和驱动为缓存键。无法确认执行设备时标为未知。
3. 自动模式只在已验证组合中选择。允许 CPU 回退时仅对兼容变体重试一次并通知原因；取消不重试，严格指定设备时失败即提示，不静默下载。

## 安装与发布流程

- AI 模型中心新增「推理运行时」页：设备列表、默认策略、模型覆盖、目录、测试、本地导入、切换、修复和卸载。首期即使没有云端 JSON 也能从本地包完成安装与使用。
- 可执行包先验证可信发布来源及摘要，再在临时目录解压，限制大小和路径，拒绝越界、链接和异常入口；验证后探测，再原子切换。包内自带哈希不能自证来源。信任方式未落地前不自动执行外部包。
- `build-runtime.yml`（仅 `workflow_dispatch`）调用可复用的 `runtime-build-core.yml`。输入为后端或全部已启用后端、平台（首期 Windows x64）、版本及可选调试符号。锁定依赖和哈希，分矩阵独立构建，检查 DLL、许可证、协议、缺设备行为，产出 ZIP、SHA-256 和构建记录。默认只上传 Actions Artifacts，不创建 Release。
- 后续 `release.yml` 复用相同构建流程，将验收通过的运行时作为独立附件随软件发布。未变化的包可复用已验证版本，不因 UI 更新强制用户重下。保存可追溯的构建输入，不依赖临时 Artifact 永久可用。普通 CI 构建成功不代表 GPU/NPU 验收通过。

## 待决：云端 JSON 分发

**暂不指定托管位置、固定 URL、远端 schema 或更新协议。** GitHub Release 是计划中的二进制发布渠道，不等于已经确定 JSON 来源。后续单独决定版本发现、渠道、镜像、签名与信任根、撤回和离线缓存策略。在线安装和自动更新依赖该决策；本地清单、手动构建、离线安装和随 Release 发布附件均不依赖它。

## Windows 离线包使用和验证

标准安装只带 CPU `infer.exe` 和同目录 CPU 版 ORT，不含模型。DirectML 属于可选包，不能只替换标准包里的 DLL。到模型中心的「推理运行时」页面，填入通过可信渠道独立获取的 **运行时 ZIP 本身** 的 SHA-256，选择内层 `directml-windows-x64-版本.zip`。不要填 GitHub 自动生成的外层 artifact 摘要。安装过程会运行包内程序进行探测，摘要不是作者签名。只导入已核实来源的包。

- 安装后支持测试、修复同版、切换到已装旧版、卸载；目录中有未知文件时拒绝自动清理。设置位于 `%LOCALAPPDATA%/AnimationAgent/runtimes.json`，不跟随工程分享。
- VITS 中文配音仍用 CPU。MODNet 可逐模型覆盖默认策略。要在允许混合执行的环境试用 DirectML，选「自动」并允许 CPU 回退。首次生成 CPU 参考蒙版并对照，验证通过后按模型摘要、包版本与摘要、设备和驱动在进程内缓存最多 32 项；身份未知时逐次对照，重启后重新验证。若，最大 Alpha 差大于 3 或加速路径失败时使用 CPU 结果，不能把单次加速内核耗时当作应用整体提速。
- 严格 DirectML 不允许算子回落。Intel Arc 140T 上 MODNet 严格模式被 ORT 拒绝；混合运行成功，384×512 合成输入与 CPU 蒙版的最大 Alpha 差为 1（0–255）。探测到设备不代表能纯 GPU 运行所有模型。
- `.github/workflows/build-runtime.yml` 手动触发，调用 `runtime-build-core.yml`。本地脚本 `.github/runtime.py` 在独立干净目录中构建，输出目录为 `dist`，不自动发布。离线模型测试见 `.github/check-runtime.py`。云端运行时目录和发布签名仍未接入。

## 构建与实机验证

[Windows x64 云构建 50984313720](https://github.com/IAFEnvoy/AnimationAgent/actions/runs/50984313720)（`4e36560`）已核对内层 ZIP、逐文件摘要、构建记录及许可证文件。脚本隔离 infer 工作区，避免依赖未入库的 `vendor/langchain_rs`；修改 infer 依赖时同步更新独立工作区锁 `.github/runtime.lock`。以下为测试产物，尚未发布。

| 0.1.0 | 字节 | 内层 ZIP SHA-256 |
| --- | ---: | --- |
| CPU | 7070920 | `08a0195a3cb17dc837493914dba115c3036b2c968fcc8eda3c2caf71e0e21516` |
| DirectML | 16907819 | `39a39cd42db2f156743d266feb97949046fa5d3d36f6bc49e67f4023f265189d` |

云端无可用 DirectML 适配器，只验证缺设备路径。本机 MODNet 复测（CPU / 混合 DirectML）：首次 242 / 4378 ms，热运行 214 / 103 ms，释放 18 / 54 ms，工作集分别从 373 降至 42 MiB、843 降至 684 MiB，本次蒙版最大差 0。该基准及 DirectML 链路单任务内复用进程，任务结束回收，不跨任务常驻；短任务不能只看热运行时间。


## 编辑器 CPU 模型驻留

- 编辑器通过 `infer.exe --rpc` 发送 `run`，按路径、适配器和经校验的文件摘要匹配唯一会话。VITS 同时保留词典和音素表，单次请求最多 8 句，依次读取有长度前缀的 WAV。任务不按模型重新排序。模型文件仍在每个任务前校验，不以会话命中绕过验证。
- 默认空闲 60 秒，范围 0–1800 秒。设为 0 时按 RPC 释放。后台每秒检查空闲时间，手动释放不会中断进行中的推理。取消、超时和协议错误丢弃该进程，不自动重发。`benchmark`、`probe`、`unload` 不复用已有会话。独立 DirectML 仍按任务建立会话并验证设备。
- 完成记录区分总耗时、加载或复用开销、实际推理时间及进程工作集。工作集由推理进程在返回结果前采样，并非显存或实时峰值。旧运行时缺失指标时不估算。
- 真实回归：先构建 release `aa_infer` 并在其旁放置 CPU ONNX Runtime。将 `AA_TEST_VITS` 指向含词典、音素表和模型的目录，`AA_TEST_MODNET` 指向包含 `model.onnx` 和 `portrait.jpg` 的目录，再执行 `cargo test --release --locked -p animation-agent --lib -- real_cpu_batch real_residency_and_release --ignored --test-threads=1`。不要把模型权重打包到发行版。
