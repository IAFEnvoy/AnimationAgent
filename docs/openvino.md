# 离线运行时回归与 OpenVINO 设备验证

这些工具是独立测试，不注册运行时、不修改模型目录或默认 CPU 套件。只使用本机文件，不下载模型、驱动或依赖，不访问付费服务。以下命令在仓库根目录运行。`target` 中的文件是本机已有测试材料，不随源码分发。

## RT06：升级、修复、回滚与卸载

Windows x64，Python 3、Rust 2024 工具链及已编译的兼容 debug 依赖。以下命令不调用 Cargo：

```powershell
$deps = 'target/rt05/harness/target/debug/deps'
python tools/runtime-upgrade.py --deps $deps
```

`--deps` 可换为其他可信的编译产物目录。需与当前 rustc 一致，包含 `anyhow`、`serde`（derive）、`serde_json`、`sha2` 0.10、`tempfile` 3、`zip` 2 各一个 rlib 和完整传递依赖。缺失或重复时终止，不自动安装或选择版本。清理本地构建缓存前需另行保留这些产物。

脚本在临时目录用 rustc 编译驱动，只有子进程的 `LOCALAPPDATA` 指向临时目录。直接引用 `crates/app/src/ai/runtime.rs`，执行真实 ZIP 解包、摘要验证、进程握手、配置持久化和文件替换。默认构造两个模拟包（1.0.0 → 1.1.0），RPC 替身只验证协议，不模拟模型推理。用独立渠道确认过的包外 SHA-256 可替换其中一个或两个包：

```powershell
# 只传 --old 时，新版本仍为模拟的 1.1.0；两包版本必须不同。会实际执行包内程序。
python tools/runtime-upgrade.py --deps $deps --old $oldZip $oldSha256 --new $newZip $newSha256
```

验收点：错误摘要及无设备包均未切换；升级后旧版本仍可探测；损坏 `build.json` 能检出并原版修复；用目录占住配置文件路径，确认安装在保存配置时失败且旧文件和配置恢复；重载设置、探测并切回旧版本；卸载非活动版本不改变策略，卸载活动版本回到 CPU。任一步失败返回非零。

本机通过两组：模拟 1.0.0 ↔ 模拟 1.1.0，以及本地 DirectML 0.1.0 ZIP ↔ 模拟 1.1.0。尚未用两个不同版本的真实发行包跑过；不覆盖 GUI 点击、签名信任根或断电恢复。

## RT08/09：按设备复跑 MODNet

本机已有 Python 3.13、OpenVINO 2026.3.0、NumPy、Pillow。脚本用 Python 3.11+ 的 `hashlib.file_digest` 检查 `crates/app/data/models.json` 中的 MODNet 摘要。需要本地已安装对应设备插件与驱动，输入一张含前景、背景的图片。纯算法测试不需要 OpenVINO、模型或硬件。

```powershell
python -B tools/runtime-openvino-test.py
$model = 'target/ai345/model.onnx'
$image = 'target/ai345/portrait.jpg'
python tools/runtime-openvino.py --model $model --image $image --devices CPU GPU
python tools/runtime-openvino.py --model $model --image $image --devices NPU
# 省略 --devices 时依次测 CPU、GPU、NPU；指定加速器也会先测 CPU。
```

- 每类设备取枚举到的第一个目标，独立子进程运行，默认每个进程 180 秒，可用 `--timeout` 调整。直接编译到目标，不用 AUTO/HETERO。检查 `EXECUTION_DEVICES`，拒绝未知、混合和不匹配的设备。仅代表插件报告的执行设备，不是逐算子硬件追踪。
- 使用同一份 ONNX，在内存中固定为 `1×3×512×512`，不改原模型。RGB 等比双线性缩放、居中补灰 128、按 `x/127.5-1` 归一化为 FP32 NCHW。输出必须为有限的 `1×1×512×512`；量化为 8 位、裁掉补边、恢复原尺寸并乘回源 Alpha。常量蒙版不作为有效样本。
- 三设备使用同一固定形状与预处理，以 OpenVINO CPU FP32 为参考，不等同于默认 ORT 动态尺寸路径。逐像素 Alpha 绝对差最大值必须 ≤ 3，不用平均误差替代。JSON 含输入摘要、设备、编译配置、首次和后续三次中位数、误差统计。掩码只保存在本次临时目录。所有目标都通过才退出 0；`unavailable`、`failed`、`no-reference`、`mismatch` 均非零，不回退冒充通过。

### 本机记录（2026-12-22）

样图 548×342，SHA-256 `1d570e49654e84c7a943918537bd9e5e1ef82920152e147c834006e235be97c9`。有效框 `[0,96,512,416)`。下表是同一次运行的毫秒数，可能命中设备驱动编译缓存，不代表无缓存冷启动或一般性能。

| 硬件 / 实际目标 | 精度提示 | 编译 | 首次 | 热中位 | 最大差 / 超限像素 | 判定 |
|---|---|---:|---:|---:|---:|---|
| Core Ultra 9 285H / CPU | FP32 | 583.8 | 143.0 | 129.3 | — | 参考 |
| Arc 140T / GPU.0 | FP32 | 1004.7 | 46.7 | 43.0 | 1 / 0 | 通过此样本 |
| AI Boost / NPU，驱动 1004778 | ACCURACY，报告 FP16 | 157.5 | 407.0 | 65.3 | 31 / 374 | 不通过 |

GPU 默认精度探索时最大差 78、569 个像素超限，因此工具显式请求 FP32。NPU 默认设置与 ACCURACY 均得到最大差 31，平均差 0.02659。NPU 的固定形状编译、执行设备和还原流程已验证，但**质量未过关，不应自动启用**。后续需检查差异区域、评估专用精度变体，并以更多不同长宽比和透明边缘素材复核；单张样图不能视作发行验收。
