# 桌面渲染后端与内存验证

两个桌面程序都使用 egui。后端在构建和启动时确定，不是用户偏好，也不改变 FFmpeg 导出或模型推理设置。

| 程序 | 后端 | 理由与配置入口 |
| --- | --- | --- |
| 动画编辑器 `animation-agent.exe` | `Renderer::Wgpu` | 保留舞台、纹理与特效管线。Windows 显式设置 `wgpu_options.surface.present_mode = wgpu::PresentMode::Fifo`，让密集鼠标输入时的画面提交与刷新同步。见 [desktop/mod.rs](../crates/app/src/desktop/mod.rs)。 |
| 剧本工作台 `aa_screenplay.exe` | `Renderer::Glow`（OpenGL） | 以文本、表单为主，无需启动动画管线。见 [Cargo.toml](../crates/screenplay/Cargo.toml) 和 [启动配置](../crates/screenplay/src/main.rs)。不套用 wgpu 的 FIFO 设置。 |
| 推理进程 `aa_infer.exe` | 无 GUI | 推理设备与窗口渲染无关。 |

规划中的素材编辑器 `aa_animate.exe` 优先评估 wgpu；纯设置或轻量管理窗口优先评估 Glow。决定前应测真实负载，而非仅比较空窗口。

## 工作台构建与复测

```toml
eframe = { version = "0.38", default-features = false, features = ["default_fonts", "glow"] }
```

在 `NativeOptions` 中仍须显式指定 `renderer: eframe::Renderer::Glow`。工作区联合构建时 Cargo 可能合并依赖特性；检查独立依赖树和体积时按包构建：

```powershell
cargo build --release --locked -p screenplay
cargo tree --locked -p screenplay | Select-String 'egui_glow|wgpu'
```

独立构建应有 `egui_glow`，无 wgpu。用相同窗口尺寸、缩放和文档分别启动两个版本，每次只运行一个测试实例。启动约 7 秒后读取该进程的 `WorkingSet64`（当前驻留物理内存，含共享页）和 `PrivateMemorySize64`（私有提交量），分别除以 `1MB`。两项不能相加。

| 本机样本（Intel Arc 140T，MiB） | 原 wgpu 工作集 / 私有提交 | Glow 工作集 / 私有提交 |
| --- | ---: | ---: |
| 空白新建 | 428 / 404 | 134 / 83 |
| 三场剧本 | 408 / 402 | 124 / 80 |

这是切换后端时的定时采样，不是峰值、显存或跨设备保证。用户复测 Glow 版本反馈良好。远程桌面和其他 OpenGL 驱动仍需实测；未实现自动回退。若再出现闪烁，记录显卡、驱动、屏幕缩放、远程会话状态，按连续悬停、输入和拖动面板复现。仅加载 WARP DLL 不能判断实际适配器。动画编辑器可在启动前将 `ANIMATION_AGENT_GPU_LOG` 设为可写日志路径；此诊断不适用于 Glow 工作台。
