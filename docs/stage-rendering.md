# 舞台预览接口（UI01 第一阶段）

`aa_core::stage` 是 `animation-agent` 包公开的 Rust 模块，实现在 `crates/app/src/render/stage.rs`。接口不要求 UI 上下文，但包仍链接编辑器依赖，尚不是可独立编译的轻量 crate。不要将其引入纯 UI 空窗对比。离线导出仍使用已有 Renderer，不经过编辑窗口。

- 宿主提供 WGPU 30 的同一 Device、Queue、适配器说明和 `Layout::for_project(&project)`，创建 `Stage::new`。每个舞台绑定一个目标纹理。普通帧只借用 `texture()`，在同设备上采样，不要调用 pixels。目标像素尺寸或宿主渲染器改变时重新创建并绑定；egui 在 View 析构时向原注册者注销。窗口缩放和平移不重建纹理。
- `Request` 借用素材根目录、已解析的工程及当前场景，`time` 为毫秒，另传 setup 和 playing。`render` 处理版本比较、跳过重复帧和后台反馈预览；`Outcome` 返回是否可显示、是否有新发布、等待状态、消息及同步绘制调用耗时。该耗时不是 GPU 完成或 Present 耗时。异步任务需在 pending/busy 时继续轮询。反馈和节点预览沿用独立 worker 回传 RGBA 的特殊路径，不能与普通舞台合并统计。
- `invalidate()` 使下一次绘制失效重算；切换工程或替换同路径素材时调用 `clear()`，同时丢弃旧 worker 和渲染缓存。根目录变化会自动清理。节点和路径编辑使用内部回调注入临时数据，不要求渲染层引用桌面控件。
- `Layout::fit` 输入逻辑坐标下的中心、可用区域、平移和缩放。`Viewport::screen` 与 `normalized` 双向映射，不裁剪舞台外坐标，以支持越界拖动；命中数据由 `hits()` 提供。宿主仍负责指针事件、工具手柄和绘制覆盖层。

复测：`cargo test --offline --locked --release -p animation-agent --lib render::stage::tests`。测试在同一设备上比较示例场景 0、400、120 ms 的直接绘制与舞台像素，验证纹理复用、缓存失效、横竖屏与坐标往返。只有验证路径回读像素。框架复测见 [UI Quick R2](UI-QUICK-R2.md)。
