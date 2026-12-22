# 工程迁移、动作编排和画面回归

本页记录 [功能清单](feature-audit.md) 中新增的操作路径。**已实现**表示已有可用入口和运行逻辑，不表示每个控件都做过人工验收。

## 手动检查

1. **旧工程**：用副本打开 1.x `.anime`。道具和背景的 X、Y 分别加上缩放后宽高的一半；定位和补间只迁移实际存在的轴。相机和文字不移位。双表优先 `screenplays`，转存 `.aaproj` 后重开不会二次平移。
2. **修改 → 选择与穿透**：设置选中层穿透，点击背后对象，再从列表恢复。锁定组合后点击成员选整组，Shift 点击深入。成组选择模式下可增减成员；取消不改工程。穿透、锁定是编辑态；隐藏图层则会影响成片。**视图 → 舞台独占视图** 临时隐藏停靠面板，点舞台上的「恢复面板」退出。
3. **剧本 → 整集剧本**：按场展开、选段跳转。打开「动作与运镜」，选新增动作起始槽，拖动时间条或拉伸右侧浅色端点。出生动作固定槽位，按字触发须先清除字序。可在同槽提前、延后或恢复默认。切镜与运镜可共存，跟随独占位置，震屏不能重复叠加。批量清除经过确认，仅删除本段筛选结果。
4. **控制 → 动作录制**：先选片段，再开启录制。属性栏可选择瞬时或补间和录制槽；画布拖动、缩放、旋转或在属性栏调整参数。取消对象选择后，属性栏改为相机。重复调整同一目标、槽位及动作类型会合并，不覆盖手工动作。结束录制后切到布景核对初始位置。录制是直接写入剧本，不是放弃即撤销的独立草稿。
5. **控制 → 只播放本场 / 只播放选中片段**：从对应起点播放，保留前文累计状态。剧本栏「编排预览」使用中央舞台显示，修改仅作用于预览草稿；应用并关闭才写回，直接关闭放弃草稿并恢复原模式和播放头。原片段变更时拒绝覆盖。声音沿用原片段。
6. **插入 → 灯光预设**：可直接创建灯光，也可在属性内容页切换。转场层支持黑幕、眼睛开合、中心孔洞和柔和光斑；设置目标及偏移，移动父组合应保持跟随。文字可改常用字号、投影模糊、字距、描边等。

## 自动化证据与边界

```powershell
cargo test --release --locked -p animation-agent --lib
cargo build --release --locked -p animation-agent -p aa_project -p aa_typography
python -X utf8 tools/audit-editing-smoke.py
python -X utf8 tools/video-overlays-smoke.py (Get-Command ffmpeg.exe).Source
```

- [迁移测试](../crates/app/src/project/coordinates.rs)覆盖旧表优先、稀疏坐标、重开幂等；[桌面冒烟](../tools/audit-editing-smoke.py)使用合成的 1.x 工程，检查源文件不变、转存后 XML 坐标、CPU 导出和真实剧本面板截图。需要 Release 目录中已有其他运行时模块及 FFmpeg。
- [时间规则](../crates/app/src/engine/action_rules.rs)覆盖同槽优先级和显式顺序、相机冲突、别名和嵌套坐标、同名动画循环、打字重播、缺省值插值、无配音估时。[操作测试](../crates/app/src/desktop/edit_tools.rs)覆盖录制合并、不修改布景、片段切换保护和停止边界。音频设备的实际尾延迟未量测。
- [动作面板](../crates/app/src/desktop/inspector/script.rs)检查空参数不会因打开控件而被改写；[面板控件](../crates/app/src/desktop/inspector/action_controls.rs)检查改序仅作用于同槽。没有逐项自动点击所有菜单、滑条和拖拽手柄。
- [GPU 像素测试](../crates/app/src/tests/render.rs)对比 ADD、SCREEN 和三种衰减、羽化；[拾取](../crates/app/src/render/transform.rs)测试透明像素和遮罩交集。[排版](../crates/app/src/render/typography.rs)测试长混排与模糊投影边缘。没有宣称与上游逐帧逐像素一致。

## 第二批功能入口与边界

- **工程面板**：[目录与文件树](../crates/app/src/desktop/panels/files.rs)可扫描多个工程；[分集卡片](../crates/app/src/desktop/panels/project_ui.rs)支持复制整场、仅复制布景及续接末帧。续接不是延长原场，退场对象和旧动作不会复制，也不会续播旧声音。图层的[渲染链](../crates/app/src/desktop/panels/render_chain.rs)可检查顺序、修复和定位遮罩。无选中对象时，属性栏显示初始取景范围，支持点击定位及框选全部。
- **素材**：[目录导入](../crates/app/src/desktop/assets/batch.rs)先预览再提交，专用音频入口默认把超过 20 秒的文件归为配乐；旧混合拖放不应用此规则。[模板管理](../crates/app/src/desktop/assets/templates.rs)可按父子关系选取布景、预览、编辑，但不复制剧本。
- **人物**：[模型工作台](../crates/app/src/desktop/library/character.rs)支持草稿、封面及跨人物复制。应用前检查匹配和跳过报告；不回写已上场实例。外部人物配置支持 ver2+。在[表情面板](../crates/app/src/desktop/library/expression.rs)按住测试说话，或为本场对白筛选缩略图。音色试听不会写入工程；第三方服务可能收费。
- **动画**：[多轨编辑](../crates/app/src/desktop/motion/panel.rs)提供独立草稿、标尺焦点快捷键、多选删除、预设映射及轨道子集预览。[舞台路径](../crates/app/src/desktop/workbench.rs)只回写当前已有关键帧的位移，旋转与缩放在轨道中编辑。跟随动作可开启平滑入场，结束后保持最后位置。
- **声音与导出**：预览混音在后台准备，检查缺音后可选择继续。[导出监视器](../crates/app/src/desktop/export_tools.rs)支持进度、取消和仅重试未完成项。取消在下一检查点生效，不中断单次 GPU 调用；ETA 不含准备与封装。已完成文件保留，目标冲突不覆盖。
- **MCP**：先 `read_scene` 获取 revision，再用 `apply_track_edits` 编辑本地轨道，或用 `preview_scene` 请求 `mode=performance`、`time_ms` 与 `include_frame=true`。返回 `frame.data` 为 Base64 布局 PNG，并非素材合成画面。素材端 `read_source` 可按当前文档、版本及帧号请求实际帧图。另可使用 [render_scene_frame 和 render_scene_contact_sheet](native-extensions.md) 获取合成图，使用 inspect_animation 和 apply_shared_track_edits 修改受支持的共享轨道。XFL 普通图层可在内存中编辑关键帧，另存为新 .anicraft 副本，不回写原文件。

## 自定义标签与专用工作台

- 在标签组点击 **＋**，或在 **⋯ / 右键 → 添加或移入标签页** 中选择面板。每个面板只保留一份，已打开的面板会移动到目标组。窄栏仅显示省空间的菜单。拖动可排序；右键可拆组、浮动、关闭组内其他标签页或为面板取别名（最多 12 字）。从「窗口」按原名找回关闭的面板。
- 在右上角「工作区 → 另存工作区」保存副本。标签名称和停靠布局随本机工作区保存，不随工程共享；旧布局默认使用原名。重置当前工作区会清除该工作区的别名。标签来源为内置面板，不执行外部脚本。
- **人物 → 人物模型工作台** 或 **窗口 → 人物模型**：单独停靠，切换标签或移动面板不更换当前工程的模型草稿。草稿不是自动保存的工程版本。
- **动作 → 打开动画工作台**：底部切换到多轨时间轴，标尺上方可操作关键帧和草稿历史；轨道属性仍在动作面板。切走动作标签恢复工程时间轴；重新打开继续编辑。保存并退出会写入工程，放弃请使用动作面板的退出确认。
- **剧本 → 编排预览**：在原标签内替换剧本列表，不再弹窗遮挡舞台。切走后可用「返回编排预览」继续。应用或放弃后恢复播放头。预览音频仍使用原片段。
- **素材 → ＋ 导入**：单文件、目录和音频分类共用入口。图片和场景模板可在缩略图与详细列表之间切换；编辑名称、标签和帧信息请切到详细列表。
