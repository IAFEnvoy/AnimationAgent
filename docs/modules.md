# Windows x64 模块部署

在仓库根目录执行 `cargo build --workspace --release --locked`。从 target/release 整套复制下表文件。只构建 bin 或单独 cargo run 可能缺少 DLL 或使用旧版。更新前退出应用。两版安装包均带示例、许可、Skills 和 FFmpeg，完整版另带字体。

| 文件 | 职责 |
| --- | --- |
| animation-agent.exe | 所有命令的入口、桌面 UI、编辑命令、MCP 服务、wgpu 渲染、预览、导出及混音 |
| screenplay.exe | 独立剧本工作台（Glow），打开 `.aascript`，与主程序共用一份 `aa_agent.dll` |
| infer.exe | CPU 推理子进程，依赖同目录 `onnxruntime.dll`，不附带模型 |
| aa_project.dll | 工程读写、旧格式转换、素材索引、分享包生成与解包 |
| aa_import.dll | FLA/XFL、SWF、动态图、序列和 PSD 导入 |
| aa_typography.dll | 字体排版、文字栅格化 |
| aa_audio.dll | [音频解码及 PCM 回调](audio-abi.md) |
| aa_agent.dll | 内置 Agent 批处理、模型调用和语音合成 HTTP 请求 |

主 EXE 直接调用 `aa_core::run`，不再加载或分发 `aa_editor.dll`。编辑器 UI 仅供主程序使用；后续仅在出现明确的独立消费者或实测隔离需求时再评估拆分，不预设共享 UI ABI。其余五个模块按功能加载。按 EXE 目录定位，成功加载后保留到进程退出。缺少导入器时仍可估算工程大小。DLL 均为受信任的进程内原生代码，无沙箱或崩溃隔离。第三方特效仍走 WGSL 插件接口。

## 接口

crates/modules 下的五个包均使用 cdylib。各模块可静态链接共享的 aa_core 源码，不使用 Rust dylib。除音频外的入口为 aa_模块名_v1，签名见 [bridge.rs](../crates/app/src/bridge.rs)，操作定义见 [services.rs](../crates/app/src/services.rs)。

```c
#include <stdint.h>
#include <stddef.h>
typedef int32_t (*Emit)(void *ctx, uint32_t tag, const uint8_t *data, size_t len);
typedef int32_t (*Entry)(uint32_t op, const uint8_t *input, size_t len, Emit emit, void *ctx);
```

输入和回调数据均借用，限同步调用期间使用。回调返回非零请求停止，UINT32_MAX 标签传递错误。调用双方分别管理内存和 panic。命令及元数据可用 UTF-8 JSON，图像、工程包等大块数据直接传字节。内部协议随整套程序发布，工程仍用 ZIP/XML。

## 性能和验证

普通画布使用 egui 的 wgpu 设备和队列，直接注册渲染目标纹理。播放、编辑和路径预览无需序列化场景、回读画面和重新上传。后台反馈和节点草稿仍用独立设备，避免窗口重配与后台队列提交并发，完成的整幅预览帧经 [CPU 映射缓冲区](stage-rendering.md) 中转，保留行跨度，省去一次整帧打包。视频、PNG 导出及磁盘检查点仍需读取像素。

历史 Windows x64 Release 实测（合并编辑器前的启动器与运行时 DLL，不含 FFmpeg、示例和符号）。

| 构建 | 总计 |
| --- | ---: |
| 七 DLL 基线 | 43,073,024 字节 |
| 合并渲染，去掉重复的 wgpu 和渲染接口 | 约 32.17 MiB |
| 集中网络请求和 Tokio 运行时 | 32,271,872 字节（30.78 MiB） |

编辑器工作线程同步请求 aa_agent.dll。语音合成不需要模型密钥，按批复用 HTTP 客户端，逐句回传音频。素材落盘、时长分析和撤销记录仍由编辑器负责。部分 Rust 标准库、serde 和错误处理代码仍会静态链接进各 DLL。老版本 aa_render.dll 不参与加载或检查点签名。

PowerShell 设置 `$env:ANIMATION_AGENT_SMOKE='canvas'` 后执行 `target/release/animation-agent.exe desktop examples/stage.aaproj`，完成后清除该变量。1280×720 本机三轮，每轮跳过前五次，取三轮中位数的中位数。普通画布主线程从绘制调用到返回耗时从 7.72 ms 降到 0.47 ms。旧路径包含同步回读和重新上传，新路径只等到命令提交，不包含 GPU 完成及屏幕呈现。此数值不能换算成实际帧率。

用 `cargo test --workspace --locked` 验证逻辑。单元测试可在进程内直接分派，实际 DLL 加载另用[安装测试](../packaging/windows/README.md)验证。
