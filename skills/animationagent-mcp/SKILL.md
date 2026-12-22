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
