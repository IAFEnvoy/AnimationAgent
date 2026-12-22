---
name: animationagent-mcp
description: 连接 AnimationAgent 的桌面或后台 MCP，读取工程、预览修改、检查成片和动画质量、编排视频、编辑轨道及另存素材副本。
---

# 连接并编辑动画工程

## 选择连接方式

- 工程已经打开：让用户点右下角「MCP → 启动本机 HTTP 服务 → 复制 HTTP 配置」，在客户端本地添加配置。使用复制出的地址和 Bearer 令牌，重启后重新获取。不要把令牌写进工程、聊天或日志。
- 离线工程：让客户端用 stdio 启动安装目录的 `animation-agent.exe`，参数为 `mcp-editor` 和工程绝对路径。不要同时用后台和桌面写同一工程。
- 后台 HTTP：先在进程环境中设置 `AA_MCP_TOKEN`（随机、至少 32 个可见 ASCII 字符），再从安装目录运行：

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
- HTTP 连接被拒先核对服务是否运行、端口及 `/mcp`；401 时重新复制当前服务配置，检查客户端是否发送 Bearer 头，不要关闭认证。
- 找不到工具：重新初始化并查看 `tools/list`，检查是否误连素材或委派模式。参数被拒先对照当前 `inputSchema`，不要把示例占位符直接传入。
- 调用返回 `isError` 即使传输成功也不代表已提交。版本过期先重读目标，比较预期变化；已生效就停止，未生效则基于新快照重新预览，差异变化时再次确认。

## 我的素材库（编辑器 MCP）

1. 仅在用户要求检索个人库时使用 `search_library`，参数 `query` 可匹配名称、标签或类型；`offset` 每页递增 50。结果中的 `id` 属于个人库，不是工程素材 ID。
2. 把选中的 `id` 和整数 `version` 交给 `inspect_library_item`。核对依赖、文件数和工程 `revision`；若依赖超过 100 项则只列出前 100 项。工程模板只能从欢迎页新建。
3. 用户确认后，调用 `import_library_item`，同时传入上述 `id`、`version` 和工程 `revision`。一次导入创建一个独立副本及其依赖，不自动放上舞台。使用返回的 `asset_id`，不要重复提交。版本过期时重新预览。工具不允许删除个人库、枚举磁盘或改动旧工程实例。
