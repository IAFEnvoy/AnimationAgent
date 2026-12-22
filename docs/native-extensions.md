# 原生扩展：素材、画面反馈与跨模块编辑

## 第一批：素材

- EXT01：GIF、APNG、动态 WebP 的有限播放次数保存到 `aaLoopCount`。素材播放结束保持最后一帧，已有工程无此字段时沿用原循环行为。
- EXT02：在 ZIP 导入预览按目录选散图，可作为独立图片或按自然文件名顺序组成序列。不是递归解压工具。
- EXT03：选择 TexturePacker / Pixi 单页 JSON，保留相邻的图集图片。支持裁切还原及旋转帧，不是骨骼动画导入。
- EXT04：SVG 保存矢量源，按显示尺寸分档栅格化。只接受受限静态内容，不执行脚本、不加载外链和嵌入图片，不提供节点编辑。
- EXT05：[普通和透明视频](ext05-video-assets.md)作为道具或背景。素材库用导入时生成的 PNG 封面；舞台和导出按时间解码，可剪辑、画中画、独立插播并混入原声。[8.1 media](ffmpeg-media.md) 已内置常用视频解码器。
- EXT06：从素材区检查缺失引用，选目录扫描候选，核对匹配后确认。只更新引用，不复制文件；冲突不自动覆盖。跨机移动前仍需整理工程资源。

## 第二批：工程工具

EXT08、09：先 `read_scene`，将当前 `revision` 原样传回。`preview_scene` 仍提供原有布局示意。真实合成使用以下两个工具，时间相对场景起点，`setup` 只接受 0；`performance` 合成字幕、已启用的水印和进度条。只允许工程内资源。返回第一块为 JSON 文本，第二块为 MCP `image`（PNG）。拼图保留输入顺序及重复时间，单次 1–8 帧。

```json
{"name":"render_scene_frame","arguments":{"scene":"s","revision":"替换为实际版本","mode":"performance","time_ms":500}}
```
```json
{"name":"render_scene_contact_sheet","arguments":{"scene":"s","revision":"替换为实际版本","mode":"performance","times_ms":[0,500,1000]}}
```

EXT10：`inspect_animation` 区分场景局部与继承定义。`apply_shared_track_edits` 使用查询得到的工程版本，只改已有素材、角色模板或自定义预设中的受支持变换和可见性轨道。共享素材的引用者受影响，已复制的模板或预设不会追溯更新。系统预设只读，不写 XFL 关键帧。

EXT11：`validate_scene` 在编辑器 MCP 可进行工程检查；隔离 Agent 只能校验本场景，检查范围见 `project_checks`。聊天「＋ 引用 → 本次向模型发送当前帧」需要用户主动勾选，发送时合成当前场景，不含未应用草稿。仅适用于支持图片的服务，可能额外计费；不把图片写入聊天历史。不会自动把整个工程发给模型。

EXT12：先 `inspect_character_model` 查人物与场景，再用 `apply_character_model` 传回 `revision` 与 `scene_revision`，`cast` 指定已有模型，`hide` 隐藏。版本过期须重新读取，不强制覆盖。共享写入和人物操作不授权给隔离的场景 Agent。

## QA04

EXT07：离屏渲染共享 wgpu Instance，串行创建适配器和设备，并发的默认离屏渲染器通过弱引用复用 Device/Queue，各自保留纹理和工程缓存。最后一个使用者退出后不常驻设备；桌面交换链及指定适配器的预览仍独立。Release 库测试编译后运行 [gpu-stability.ps1](../tools/gpu-stability.ps1)，默认单线程一轮、八线程五轮，输出驱动、各轮日志和 Windows 应用错误事件到 `target/gpu-check-*`。这是并发回归检查，不足以证明历史 Vulkan 崩溃根因已消除。

## 复验

- `cargo test --release --locked -p animation-agent --lib`。另行执行 [视频专项测试](ext05-video-assets.md)。
- 构建 Release 主程序和对应 DLL 后，运行 `python -B -X utf8 tools/extensions-smoke.py`（需要 Pillow、media 或完整 FFmpeg），覆盖导入、stdio 和 HTTP 合成、校验、共享编辑、人物和旧版本拒绝。
- `python -B -X utf8 tools/agent-acceptance.py`：真实 Agent DLL、本机模拟服务，检查图片请求与历史隔离、提问续接、取消、场景隔离和重试。不验证第三方模型的看图能力。

此前实测：Release 库测试 399 通过、9 忽略，其中两项视频测试单独运行通过。Intel Arc 140T（32.0.101.8826）专项每轮 19 项，串行 1 轮及八线程 5 轮全部通过，未记录匹配的应用崩溃事件。两套 Python 验收脚本均通过。未逐项手测 GUI。

## 五批扩展验收

图片、组蒙版、富文本和声音的支持边界见[导入说明](imports.md)。矢量面板的「在曲线交点插入节点」只拆分曲线，不焊接轮廓；联动删除针对正向或反向重合边。文字遮罩按字形透明度裁切，嵌套遮罩取交集。

### MCP 关键帧编辑

1. 用 `read_source` 设置 `include_timeline=true`，检查 `key_editable`、`restriction` 和 `keyframes`，获取元素 ID。仅支持未锁定的独立普通层，不编辑补间、脚本、音轨或骨骼层。
2. 同一工具传入 `document`、`revision`、当前 `frame`、目标 `preview_frame` 和 `compare_edits`。对比在隔离副本执行，返回 `frame_image`、`after_image`、`changed_pixels` 和 `applied=false`。
3. 确认后用 `apply_source_edits` 提交。操作为 `insert_key`、`copy_key`、`key_transform`、`key_color`、`key_duration`。帧号从 0 开始，每批最多 128 项，不覆盖已有关键帧。版本过期拒绝提交，批内失败整体回滚。
4. `save_source_copy` 只创建新 `.anicraft`，不改写 XFL/FLA。共享工程轨道和源素材编辑是两条不同路径。

Release 两库共 565 通过、15 忽略。`python packaging/windows/keyframe_smoke.py` 通过真实 stdio 客户端比较合成 XFL，800 个像素变化，保存副本重开后与预览相同，原文件未变。`python tools/merge-dialog-smoke.py` 驱动 Windows 原生冲突框，验证保留本地、采用传入、取消整批不落盘和撤销。GPU 结果见[批量回归](qa-batch.md)。
