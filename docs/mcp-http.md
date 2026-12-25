# MCP：Streamable HTTP 与桌面直连

> **只限可信本机使用。** 所有 MCP HTTP 模式（桌面、后台编辑器、素材、Agent）只监听 IPv4 回环地址 `127.0.0.1`，无需 Token。局域网设备不能直接连接，但本机其他进程和其他登录用户也可能读写开放的文档。后台 `agent` 模式还可能调用付费模型并外发场景。共享电脑上优先使用 stdio，不要转发端口、建立隧道或通过反向代理公开服务。不用时关闭监听。

## 已打开的文档

在主工程或素材标签页右下角点击 **MCP → 启动 HTTP 并记住此工程（素材为启动本机 HTTP 服务） → 复制 HTTP 配置**。将 `mcpServers` 里的条目合并到外部客户端。客户端只需填写复制出的完整 URL，使用 `127.0.0.1` 而非 `localhost`，端口以界面为准。多个文档请使用不同的配置条目名。

```json
{"mcpServers":{"animation-live":{"type":"http","url":"http://127.0.0.1:17863/mcp"}}}
```

从有认证的版本升级时，请重新开启一次服务并更新地址，删除旧客户端配置中的 `bearer_token_env_var` 或 `Authorization`。无需设置 `AA_MCP_TOKEN`。旧版加密监听配置不会自动开启免认证服务。

默认不监听。主工程首次手动开启后，本机只保存工程路径和端口。正常重开同一工程会复用，不自动授权其他路径。手动关闭会清除记录；安全启动不恢复，端口冲突不会换端口。素材会话仍是临时监听。蓝色表示监听中，绿色数字统计当前文件的 stdio 和直连 HTTP 会话。客户端正常 DELETE 后移除，意外掉线的 HTTP 会话最多保留 30 分钟。独立后台进程不计入桌面直连数。点击「关闭 HTTP 服务」停止监听。切换素材标签不改变绑定；关闭该素材、切换主工程路径或退出程序会停止相应服务。

- 工程：`list_scenes`、`read_scene`、`apply_commands`。读的是当前内存数据；写操作检查版本，暂有未保存修改、正在拖动或执行任务时请稍后重读。提交后更新桌面并纳入撤销历史。旧格式导入工程先另存为 `.aaproj`。
- 桌面工程 `request_agent_task`：先 `read_scene`，传 `scene`、`revision`、`task`（最多 4000 字）。默认返回 `pending_confirmation`，等待本机用户点击启动。启用接管后返回 `started`，表示已启动而非已完成。不要重复派发。两种模式都在 Agent 面板新建独立工作会话，可查看流式回复、工具和用量或停止。独立 `mcp-agent` 进程的 `delegate_scenes` 不会同步聊天记录。
- 保存返回的 `task_id`，用 `get_agent_task(task_id)` 每隔数秒查询。用 `list_agent_tasks` 列出当前任务、等待队列和最近 32 条历史索引。换工程、关闭监听或重启后清空。不会返回思考过程和其他会话。可查看 `round`、`round_limit`、工具记录数和模型提供的可选 `plan`。模型计划是意图而不是实际进度证明。
- `pending_confirmation` 等待启动；`running` 执行中；`awaiting_user` 需要本机回答；`awaiting_confirmation` 等待本机采纳。终态：`applied` 已写入、`completed` 仅回复、`failed` 失败、`rejected` 拒绝、`stopped` 停止。成功回复最多返回 2000 字。不要因断线重复派发。
- `control_agent_task(task_id, action)` 只控制正在执行的委托。`pause` 在下一轮前暂停，当前请求可能已计费，若本轮即结束会直接进入结果状态；`pausing` 或 `paused` 可 `resume`，`stop` 放弃未提交修改。不会代确认、代答或重发已失败的任务。
- 在请求中指定 `visual_review: true` 和可选 `time_ms`（默认 0），会在本机单独确认后，将目标场景当前版本的演出帧交给支持图片的模型。有候选修改时先做本地布局和语速诊断，必要时尝试缩小单个静态道具的越界位移；其余新增问题拦截。之后在内存中渲染候选场景最多 5 个时点的拼图，发给所选视觉服务额外复核（默认主模型，启用[独立视觉模型](agent.md#独立视觉与预算)后由该服务看图，主模型接收文字观察）。只有明确 PASS 才放行；取消、拒绝、无法渲染或输出不明确均不提交。抽帧不等于完整审片。
- 右下角「MCP → 完全接管 · 自动启动 Agent 并直接写入场景」仅对当前工程的本次 HTTP 监听有效。关闭监听、切换工程或重启后恢复默认，不随自动监听设置保存。**本机 HTTP 无认证，开启后所有能访问该端口的本机程序都能触发模型调用，可能外发场景数据并产生费用。** 开启前先保存并回读校验当前工程快照（包含未保存编辑，不复制外部素材），失败则不开启。恢复中心按工程独立保留最近 5 份「MCP 完全接管前」快照。接管期间派发的 MCP Agent 任务通过校验后自动写入，可撤销。关闭接管后尚未完成的任务回到人工确认。普通聊天不自动写入，视觉复核仍需本机批准发图。
- 运行中可通过「窗口」菜单切换工作区、开关面板，或调整面板大小和停靠位置。点击状态栏「Agent 回复中」可返回会话。运行和等待采纳期间不能编辑工程；采纳后重新 `read_scene` 核对结果。
- 素材：`read_source`、`navigate_source`、`apply_source_edits`、`save_source_copy`。与桌面共享元件、帧和未保存修改。[普通层关键帧编辑与修改前后对比](native-extensions.md#mcp-关键帧编辑)只保存为新的 `.anicraft` 副本。仅连接可信客户端，写操作不会逐次弹窗。

## 固定地址及无窗口后台

默认地址为 `http://127.0.0.1:17863/mcp`，同时运行多个服务请指定不同端口。Windows Release 示例：

```powershell
.\animation-agent.exe mcp-http "D:\Projects\demo.aaproj" editor 17863
```

| 参数 | 行为 |
| --- | --- |
| `mcp-http <工程> editor [端口]` | 无窗口读写磁盘工程，不同步已有桌面视图 |
| `mcp-http <素材> source [端口]` | 无窗口打开素材，所有客户端共享此进程中的副本，结束前请先调用 save_source_copy |
| `mcp-http <工程> agent [端口]` | 后台派发 delegate_scenes，执行可能产生模型费用 |
| `desktop-http <工程或素材> [端口]` | 启动桌面，为指定文档自动开启固定端口直连 |

后台模式不会注册开机自启。不要用后台和桌面两条路径同时写同一工程。仅绑定 IPv4 回环地址，检查 Host 和 Origin；会话 ID 用于区分连接，不是客户端认证。使用 Streamable HTTP 的 POST JSON 响应模式，通知返回 202，支持 DELETE 会话终止，不提供独立 GET 事件流。单次请求体上限 4 MiB，最多 64 个会话。超时后先重读状态再决定是否重试写入。

## 测试

构建 Release 后在仓库根目录运行 `python -B packaging/windows/http_smoke.py <测试FLA路径>`（需要 Python MCP SDK）。脚本使用临时副本，测试三个后台端点和两个真实桌面进程，不派发付费模型任务。原 stdio 测试使用 `packaging/windows/mcp_smoke.py`。

## 质量检查与预览

先读 `read_scene` 的 `revision`。用同一 `scene` 和 `revision` 调用 `check_animation_quality`，在场景相对时间上取含首尾的 9 个样本，报告完全离开镜头的对象、每秒超过 12 个非空白字符的台词和旁白。返回 `warnings` 总数、至多 40 项 `issues` 及 `truncated`。这是布局和语速提示，不会解码素材、判断遮挡或代替成片审查。

`preview_commands` 和 `preview_track_edits` 分别接受与 `apply_commands`、`apply_track_edits` 相同的参数，只在副本上执行并返回至多 64 项字段差异和修改后的质量提示。预览不锁定版本；如果提交前发生编辑，应重新读取并预览，不可跳过冲突。桌面聊天的修改在用户确认之前不写入，放弃后不采纳对应模型历史。外部 MCP 的直接写入工具仍按原权限运行，并不强制弹窗。


### 排队和跨场景委托

- 默认忙时拒绝。显式传 `enqueue:true` 才在忙时入队，最多等待 12 个任务。排队返回 `queued` 和从 1 开始的 `position`，通过 `control_agent_task(action="stop")` 取消。任务不跨重启。关闭接管后，排队项目需要本机确认，不会因重新开启而自动提权。
- 可在原始 scene、revision、task 之外附加 `additional_scenes:[{"scene":"scene_2","revision":"读到的版本"}]`，共最多 8 场。每场分别调用模型，分享按请求顺序生成的简短片段提要，不会把第一场的未采纳回复当成后续事实。审核通过后整批提交，视觉复核仅限单场。启动前重新核对全部版本；同场前序任务如果已写入，后续旧请求会标记 failed，不自动重放。
- Agent 栏「工程记忆」可手填关系、常用素材和规范。独立保存到本机用户目录的 SQLite，按工程路径隔离，不随工程分享，不随聊天删除。保存后的内容会随新请求发给模型，包括本机 MCP 委托。不要输入密钥；不再需要时手动清除。
