# 舞台预览接口（UI01 / DLL04）

`aa_core::stage` 是 `animation-agent` 包公开的 Rust 模块，实现在 `crates/app/src/render/stage.rs`。接口不要求 UI 上下文，但包仍链接编辑器依赖，尚不是可独立编译的轻量 crate。不要将其引入纯 UI 空窗对比。离线导出仍使用已有 Renderer，不经过编辑窗口。

- 宿主提供 WGPU 30 的同一 Device、Queue、适配器说明和 `Layout::for_project(&project)`，创建 `Stage::new`。每个舞台绑定一个目标纹理。普通帧只借用 `texture()`，在同设备上采样，不要调用 pixels。目标像素尺寸或宿主渲染器改变时重新创建并绑定；egui 在 View 析构时向原注册者注销。窗口缩放和平移不重建纹理。
- `Request` 借用素材根目录、已解析的工程及当前场景，`time` 为毫秒，另传 setup 和 playing。`render` 处理版本比较、跳过重复帧和后台反馈预览；`Outcome` 返回是否可显示、是否有新发布、等待状态、消息及同步绘制调用耗时。该耗时不是 GPU 完成或 Present 耗时。异步任务需在 pending/busy 时继续轮询。反馈和节点预览沿用独立 worker 回传 RGBA 的特殊路径，不能与普通舞台合并统计。
- `invalidate()` 使下一次绘制失效重算；切换工程或替换同路径素材时调用 `clear()`，同时丢弃旧 worker 和渲染缓存。根目录变化会自动清理。节点和路径编辑使用内部回调注入临时数据，不要求渲染层引用桌面控件。
- `Layout::fit` 输入逻辑坐标下的中心、可用区域、平移和缩放。`Viewport::screen` 与 `normalized` 双向映射，不裁剪舞台外坐标，以支持越界拖动；命中数据由 `hits()` 提供。宿主仍负责指针事件、工具手柄和绘制覆盖层。

复测：`cargo test --offline --locked --release -p animation-agent --lib render::stage::tests`。测试在同一设备上比较示例场景 0、400、120 ms 的直接绘制与舞台像素，验证纹理复用、缓存失效、横竖屏与坐标往返。普通舞台仅在验证时回读像素。框架复测见 [UI Quick R2](UI-QUICK-R2.md)。

## UI01：舞台边界与一致性

主编辑器继续使用 egui + WGPU。保留 `aa_core::stage` 模块，暂不拆独立 crate：舞台仍需访问时间轴、插件注册表、素材、字体、反馈历史及项目版本，目前没有第二个独立宿主需要整套依赖。若以后出现独立播放器，再将这些依赖和渲染器一起划界，而不是先复制一套渲染逻辑。

- `visible()` 表示当前版本是否有可显示的纹理，不等同于本次新发布 `published`。同场景拖动时可保留上一帧；切换版本或显式失效时隐藏旧画面和命中区。`ready` 在最终帧被取走后仍可为真。连续向前播放可接收前一个采样点，倒放跳转、切场、拖帧、切换编辑模式则先废弃排队结果再派发任务。
- `feedback_seek_switch_and_export_parity` 在 97×55 非对齐行宽下连续切换 32 次，再对照导出使用的 `Renderer::draw_scene`，比较 400、80、240、0 ms 的 RGBA 以及 64×64 补边、裁切、模糊适配。验证的是编码前画面，不要求有损视频逐字节一致，也不把不同分辨率的栅格结果混作同一画面。

## DLL04：后台传输与窗口并发

保留独立设备。窗口 Surface 的配置由 eframe 管理，后台队列不应在重配期间向窗口设备并发提交。普通舞台已直接共享纹理；异步反馈与节点草稿的整幅预览由 worker 完成回读和映射，再将映射缓冲区及行跨度交给主线程 `write_texture`。不再逐行打包成第二份 RGBA Vec，每张 1280×720 帧少分配、复制约 3.52 MiB。**仍有 GPU 回读和重新上传**。单节点缩略图需要 egui 的颜色图像，仍使用紧密排列的 RGBA；磁盘检查点和导出也保留原路径。

本机 Intel Arc 140T，Release，两台逻辑设备，交替执行、各预热 5 次、采样 30 次。下表为回读至接收队列排空的耗时（毫秒），不含绘制、线程调度、egui 颜色转换或屏幕呈现；320×180 是节点尺寸的传输对比，不是节点面板端到端加速。

| 尺寸 | 原打包 p50 / p95 | 映射直传 p50 / p95 |
|---|---:|---:|
| 320×180 | 1.111 / 1.822 | 0.976 / 1.500 |
| 1280×720 | 3.057 / 4.307 | 1.401 / 2.692 |

复测（Windows PowerShell，在仓库根目录）：

```powershell
cargo test --release --locked --offline -p animation-agent --lib
$env:ANIMATION_AGENT_TRANSFER_BENCH='1'
try { cargo test --release --locked --offline -p animation-agent --lib transfer_parity -- --nocapture } finally { Remove-Item Env:ANIMATION_AGENT_TRANSFER_BENCH }
cargo build --release --locked --offline -p animation-agent
python tools/stage-smoke.py
```

[窗口测试脚本](../tools/stage-smoke.py) 在隔离目录从 `post-feedback.aaproj` 生成两场景副本，驱动原生窗口和 egui 时间轴指针事件，切换场景、调整窗口、循环 0.25–6 倍缩放，最后定位到 5.2 秒并等待 20 秒场景预热至第 500 帧。检查拖动响应、窗口宽度变化、预热中重配请求、后台错误及磁盘检查点。不是操作系统物理鼠标测试或人工闪屏判定。

本机 Vulkan / Fifo 三轮独立冷缓存测试均通过。每轮记录到 49 次控件拖动响应（不是 49 次独立手势），窗口逻辑宽度 1360、1120、1300、1220，预热期间确实发出了调整窗口的请求，均生成第 500 帧检查点。
