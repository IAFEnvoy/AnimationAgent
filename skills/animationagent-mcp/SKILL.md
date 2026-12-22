---
name: animationagent-mcp
description: 连接 AnimationAgent 的桌面或后台 MCP，读取工程、预览修改、检查动画质量、编辑轨道及另存素材副本。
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

- FLA 等源素材用 `mcp-source`，先 `read_source`，再按返回的 `document`、`revision` 和 `frame` 执行 `navigate_source` 或 `apply_source_edits`。使用最新版本调用 `save_source_copy`，回报新副本位置，不覆盖原件。
- `mcp-agent` 的 `delegate_scenes` 可能调用付费模型并外发内容，只在用户明确同意后使用。

## 视频剪辑与插播（仅编辑器 MCP）

用 `inspect_video_clips({"scene":"场景ID"})` 获取视频素材、当前场景视频对象及有效剪辑。以下示例中的 `revision` 是该工具返回的工程版本，`scene_revision` 是场景版本。先调用 `preview_video_clip` 检查变更和质量提示，再用同一组参数调用 `apply_video_clip`。桌面提交前先保存并结束编辑，提交后可撤销。版本冲突时重新检查，不要直接重试。

- 仅修改已有对象，未提供的字段和裁剪边保持原值，不修改源文件：
  `{"scene":"s1","revision":"工程版本","scene_revision":"场景版本","op":"edit","object":"o1","videoClip":{"sourceInMs":500,"sourceOutMs":4500,"startMs":200,"playbackRate":2,"endMode":"hold","audioEnabled":true,"volume":0.8,"fadeInMs":100,"fadeOutMs":200,"crop":{"left":0.1}}}`
- 在指定当前场景后插入独立视频场景，使用已有道具或背景视频素材，不传对象 ID：
  `{"scene":"s1","revision":"工程版本","scene_revision":"场景版本","op":"insert_scene","asset":"v1","videoClip":{"sourceInMs":500,"sourceOutMs":3500,"audioEnabled":true}}`。插播从零开始，`videoClip:{}` 使用默认值。预览生成的 ID 是临时的，后续读取使用提交返回的 `scene` 和 `object`。

入出点使用源毫秒，起点和淡入淡出使用场景毫秒。倍速 0.25–4，音量 0–2，结束模式 `hide|hold|loop`。裁剪为 `left/top/right/bottom` 各边比例，对边之和不超过 0.99。缩短片段时同步检查淡入淡出是否超过新时长。
