---
name: animationagent-mcp
description: 连接 AnimationAgent 的桌面或后台 MCP，读取工程、预览修改、检查成片和动画质量、编排视频、编辑轨道及另存素材副本。
---

# 连接并编辑动画工程

## 选择连接方式

- 工程已经打开：点右下角「MCP → 启动 HTTP 并记住此工程 → 复制 HTTP 配置」。客户端只需复制出的 URL，不配置认证头或环境变量。仅绑定 `127.0.0.1`，本机其他程序也可读写，只在可信设备使用，不要转发端口。
- 委托桌面内置 Agent：先 `read_scene`，再用最新 `scene`、`revision`、`task` 调用 `request_agent_task`。`pending_confirmation` 表示等用户启动，`started` 表示当前监听已开启接管且任务已启动。完全接管会自动写入通过校验的方案，但启动不代表完成。保存 task_id 并低频调用 get_agent_task；awaiting_user 和 awaiting_confirmation 请用户在桌面处理，applied 后重读场景。不要重派。仅在用户要求时用 control_agent_task 的 pause、resume、stop；暂停在下一轮前生效。视觉模型可选 visual_review=true 和 time_ms，外发原帧、候选拼图及额外复核另需确认。忙时明确需要排队才传 enqueue=true；用 list_agent_tasks 查询等待顺序与历史。跨场景可传 additional_scenes 数组（每项 scene、revision），最多额外 7 场。旧版本失效要重读，不自动重放。
- 离线工程：让客户端用 stdio 启动安装目录的 `animation-agent.exe`，参数为 `mcp-editor` 和工程绝对路径。不要同时用后台和桌面写同一工程。
- 后台 HTTP：从安装目录运行（后台 Agent 可能外发数据并产生费用）：

```powershell
.\animation-agent.exe mcp-http "D:\Projects\demo.aaproj" editor 17863
```

客户端使用 Streamable HTTP 地址 `http://127.0.0.1:17863/mcp`。仅限本机。若要启动带窗口的固定端口服务，改用 `desktop-http "D:\Projects\demo.aaproj" 17863`。

## 先预览，再提交

1. 初始化后用 `tools/list` 核对能力。调用 `list_scenes`，根据用户指定的分集和场景取得 ID，不猜测 ID。调用 `read_scene`，保留 `revision`。
2. 例如改标题，先把下面的占位值换成上一步返回值，调用 `preview_commands`：

```json
{"scene":"场景ID","revision":"读取到的版本","commands":[{"op":"title","text":"雨夜"}]}
```

3. 核对 `changes`、`quality` 和 `truncated`。轨道编辑对应 `preview_track_edits`。将重要变化告诉用户，未经授权不要写入。确认后用相同参数调用 `apply_commands` 或 `apply_track_edits`。版本冲突、超时或断线时先重读，不能盲目重放写操作。
4. 再次读取场景核对结果。`check_animation_quality` 提示出镜和语速风险；`preview_scene` 只看布局，需要像素结果时用 `render_scene_frame` 或 `render_scene_contact_sheet`，参数以客户端列出的 schema 为准。

## 生产诊断与限范围批量修改

1. 编辑器调用 `diagnose_project`，按 `next_offset` 翻页时带原 `project_revision`。单场景用 `scene` 和 `revision` 调用 `diagnose_timeline` 查看剧本块起止毫秒、动作与轨道问题，调用 `list_production_tasks` 获取 P0/P1 待办。清单按当前状态重新生成，不保存完成状态。`project_checks=false` 表示没有核对本地文件。
2. `preview_scene_batch` 的 `scope` 默认不允许修改。按用户授权列出 `blocks`（文本块 ID）、`objects`（本地动画或视频对象 ID）、`title`（标题开关）。`steps` 按顺序执行：`commands` 仅接受标题和文本，`tracks` 传 `object`、`animation` 和 `edits`，`video` 传剪辑 `edits`。每场景最多 32 步、128 项编辑。
3. 用户限定时间时必须加 `scope.time_range`，使用场景内半开区间 `[start_ms,end_ms)`，不能用其他工具绕过。仅允许完整落入区间、不带动作和配音配置、改后时长不变的旁白或对白。标题、轨道、视频、跨界及无法确认影响范围的编辑均拒绝，先询问用户，不自行放宽。例：

```json
{"scene":"场景ID","revision":"读取到的版本","scope":{"blocks":["line"],"time_range":{"start_ms":0,"end_ms":2000}},"steps":[{"kind":"commands","commands":[{"op":"text","id":"line","text":"早安"}]}]}
```

4. 编辑器跨场景用 `preview_project_batch`，传 `project_revision` 和 `plans`（1–8 个不同场景，每项采用上面的结构）。核对差异并取得用户授权后，原样追加 `preview_id` 调用对应 `apply_scene_batch` 或 `apply_project_batch`。任何一步失败都不提交；版本或参数变化须重新预览。
5. 静态诊断不代表已渲染。编辑器可用 `render_self_check`，参数同 `render_scene_contact_sheet`，选 1–8 个 `times_ms`。透明、纯色或不同时间画面一致只提示人工复核，不代表导出失败。内置 Agent 只能处理当前场景，不能做工程批次或真实渲染自检。

## 素材和委派

- FLA 等源素材用 `mcp-source`，先 `read_source`，再按返回的 `document`、`revision` 和 `frame` 执行 `navigate_source` 或 `apply_source_edits`。关键帧先 `read_source(include_timeline=true)`，只改 `key_editable=true` 的独立普通层。以当前三项凭据传 `preview_frame` 和 `compare_edits` 预览前后 PNG；确认后把同批 `edits` 交给 `apply_source_edits`。可用 `insert_key`、`copy_key`、`key_transform`、`key_color`、`key_duration`。使用最新版本调用 `save_source_copy`，回报新副本位置，不覆盖原件。
- `mcp-agent` 的 `delegate_scenes` 可能调用付费模型并外发内容，只在用户明确同意后使用。

## 视频剪辑与插播（仅编辑器 MCP）

用 `inspect_video_clips({"scene":"场景ID"})` 获取视频素材、当前场景视频对象及有效剪辑。以下示例中的 `revision` 是该工具返回的工程版本，`scene_revision` 是场景版本。先调用 `preview_video_clip` 检查变更和质量提示，再用同一组参数调用 `apply_video_clip`。桌面提交前先保存并结束编辑，提交后可撤销。版本冲突时重新检查，不要直接重试。

- 仅修改已有对象，未提供的字段和裁剪边保持原值，不修改源文件：
  `{"scene":"s1","revision":"工程版本","scene_revision":"场景版本","op":"edit","object":"o1","videoClip":{"sourceInMs":500,"sourceOutMs":4500,"startMs":200,"playbackRate":2,"endMode":"hold","audioEnabled":true,"volume":0.8,"fadeInMs":100,"fadeOutMs":200,"crop":{"left":0.1}}}`
- 在指定当前场景后插入独立视频场景，使用已有道具或背景视频素材，不传对象 ID：
  `{"scene":"s1","revision":"工程版本","scene_revision":"场景版本","op":"insert_scene","asset":"v1","videoClip":{"sourceInMs":500,"sourceOutMs":3500,"audioEnabled":true}}`。插播从零开始，`videoClip:{}` 使用默认值。预览生成的 ID 是临时的，后续读取使用提交返回的 `scene` 和 `object`。

入出点使用源毫秒，起点和淡入淡出使用场景毫秒。倍速 0.25–4，音量 0–2，结束模式 `hide|hold|loop`。裁剪为 `left/top/right/bottom` 各边比例，对边之和不超过 0.99。缩短片段时同步检查淡入淡出是否超过新时长。

## 成片检查（导出前）

桌面入口「文件 → 导出 → 成片检查（当前场景）」。检查整集时用 `list_scenes` 枚举，逐场景调用 `read_scene`，再用它的 **场景版本** 调用 `check_final_cut`。不要传 `inspect_video_clips.revision`（工程版本）。示例请求参数：

```json
{"scene":"s1","revision":"场景版本"}
```

- 先看 `project_checks`：编辑器会检查工程引用及本地文件；单场景 Agent 不读本地文件。按 `issues[].location`、`object` 或 `time_ms` 定位问题。`ok` 只表示无确定错误，`truncated` 表示问题未列全。
- 例如 `missing_asset` 先修复源文件引用；`video_cut_short` 先确认是否有意截断；`video_silent` 核对是否希望保留原声。九点布局和语速仅供复核。修改后重读版本再检查，报告逐场景的错误和提示，不把抽样当作成片通过。
- 在入点、转场前后、尾帧用 `render_scene_frame` 复核。检查不解码音视频，不保证无黑帧、爆音或音画偏移，交付前播放导出文件。

## 内置 Agent：两段视频顺接

用户指令示例：「把片头 0.5–2.5 秒按 2 倍速放在开头，随后接 2 秒正片，片头静音，正片淡入 100 毫秒。」先从场景快照确认两个对象、可用源区间和场景长度至少 3000 ms。片头占 `(2500-500)/2 = 1000` ms。下面是内部 `preview_video_edits` 的参数；核对差异后经授权以同参调用 `apply_video_edits`，同一对象只列一次：

```json
{"scene":"s1","revision":"场景版本","edits":[{"object":"intro","videoClip":{"sourceInMs":500,"sourceOutMs":2500,"playbackRate":2,"startMs":0,"endMode":"hide","audioEnabled":false}},{"object":"main","videoClip":{"sourceInMs":0,"sourceOutMs":2000,"playbackRate":1,"startMs":1000,"fadeInMs":100,"endMode":"hide"}}]}
```

这两个批量工具仅供内置单场景 Agent，不是外部 MCP 工具。若没有内联视频时长或已知 `videoClip.sourceOutMs`，不要猜测；改走编辑器 `inspect_video_clips`。外部客户端按上文逐对象预览、提交，每次提交后刷新双版本，不能把多次写入说成一个原子操作。

## 常见连接与提交错误

- stdio 初始化即断开：确认可执行文件和工程是两个独立的绝对路径，模式是第一个参数，工程是第二个参数。检查 stderr，不向 stdout 写调试文本。
- HTTP 连接被拒先核对服务、端口及 `/mcp`；403 时检查 Host 是否与复制的 `127.0.0.1:端口` 完全一致，以及 Origin 是否同源。
- 找不到工具：重新初始化并查看 `tools/list`，检查是否误连素材或委派模式。参数被拒先对照当前 `inputSchema`，不要把示例占位符直接传入。
- 调用返回 `isError` 即使传输成功也不代表已提交。版本过期先重读目标，比较预期变化；已生效就停止，未生效则基于新快照重新预览，差异变化时再次确认。

## 我的素材库（编辑器 MCP）

1. 仅在用户要求检索个人库时使用 `search_library`，参数 `query` 可匹配名称、标签或类型；`offset` 每页递增 50。结果中的 `id` 属于个人库，不是工程素材 ID。
2. 把选中的 `id` 和整数 `version` 交给 `inspect_library_item`。核对依赖、文件数和工程 `revision`；若依赖超过 100 项则只列出前 100 项。工程模板只能从欢迎页新建。
3. 用户确认后，调用 `import_library_item`，同时传入上述 `id`、`version` 和工程 `revision`。一次导入创建一个独立副本及其依赖，不自动放上舞台。使用返回的 `asset_id`，不要重复提交。版本过期时重新预览。工具不允许删除个人库、枚举磁盘或改动旧工程实例。

## 场景编辑速查

- 已有当前快照时，直接取 scene.id 和顶层 revision；否则先 read_scene。示例 ID、坐标和版本必须换成实际值。只用当前工具列表，不需要反复列场景或探测参数。
- 改一句用 op=text；追加旁白用 op=narrate（生成 narration 块）；给已有段落追加动作用 op=action，block 填段落 ID。先 preview_commands，核对差异后用完全相同参数单独调用一次 apply_commands。预览不写入。失败按错误路径修正，不重复提交相同错误；信息不足时询问用户。

```json
{"scene":"scene-a","revision":"REV","commands":[{"op":"action","block":"action","action":{"id":"lift","type":"tween_transform","target":"actor","category":"duration","slotIndex":0,"slotSpan":1,"easing":"easeInOut","params":{"rotation":0.25}}}]}
```

- set_script.blocks 是完整替换，只有空剧本或明确需要重排时使用，保留所有无关块、动作、ID 和扩展字段。不要为动一个关节重写 setup。块必须有唯一 id、type、actions（无动作填 []）。type 仅 action（duration 毫秒）、narration（text）、dialogue（text、instanceId）。对白/旁白时长取配音或估算，不靠 duration；连续块时长相加，同时动作放同块。
- 内层 actions[] 必填 id、type、target 字符串和整数 slotIndex。action 块只有一个槽（0，跨度 1），回位另开块。对象 target 用 setup.objects[].id，不是名称。关节保留 parentId、枢轴和原轨道，rotation 是局部目标弧度，回位用初始值，不一定为 0。运镜用 camera_move，避免同槽镜头冲突。

```json
{"scene":"scene-a","revision":"REV","commands":[{"op":"set_script","blocks":[{"id":"shot","type":"action","duration":1000,"actions":[{"id":"pan","type":"camera_move","target":"camera","category":"duration","slotIndex":0,"slotSpan":1,"params":{"x":120}}]},{"id":"voice","type":"narration","text":"他愣住了。","actions":[]}]}]}
```
