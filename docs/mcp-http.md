# MCP：Streamable HTTP 与桌面直连

## 已打开的文档

在主工程或素材标签页右下角点击 **MCP → 启动本机 HTTP 服务 → 复制 HTTP 配置**。将 `mcpServers` 里的条目合并到外部客户端。也可以分别填写完整的 `/mcp` 地址与令牌，认证请求头为 `Authorization: Bearer <令牌>`。不要公开配置或将它提交到版本库。多个文档同时接入时请使用不同的配置条目名。

默认不监听。通过按钮启动会分配随机端口及令牌，重启后需更新配置。蓝色表示监听中，绿色数字统计当前文件的 stdio 和直连 HTTP 会话。客户端正常 DELETE 后移除，意外掉线的 HTTP 会话最多保留 30 分钟。独立后台进程不计入桌面直连数。点击「关闭 HTTP 服务」停止监听。切换素材标签不改变绑定；关闭该素材、切换主工程路径或退出程序会停止相应服务。

- 工程：`list_scenes`、`read_scene`、`apply_commands`。读的是当前内存数据；写操作检查版本，暂有未保存修改、正在拖动或执行任务时请稍后重读。提交后更新桌面并纳入撤销历史。旧格式导入工程先另存为 `.aaproj`。
- 素材：`read_source`、`navigate_source`、`apply_source_edits`、`save_source_copy`。与桌面共享元件、帧和未保存修改。[普通层关键帧编辑与修改前后对比](native-extensions.md#mcp-关键帧编辑)只保存为新的 `.anicraft` 副本。仅连接可信客户端，写操作不会逐次弹窗。

## 固定地址及无窗口后台

事先通过进程环境变量 `AA_MCP_TOKEN` 设置随机令牌（至少 32 个可见 ASCII 字符）。客户端使用相同的 Bearer 令牌。默认地址为 `http://127.0.0.1:17863/mcp`，同时运行多个服务请指定不同端口。Windows Release 示例：

```powershell
.\animation-agent.exe mcp-http "D:\Projects\demo.aaproj" editor 17863
```

| 参数 | 行为 |
| --- | --- |
| `mcp-http <工程> editor [端口]` | 无窗口读写磁盘工程，不同步已有桌面视图 |
| `mcp-http <素材> source [端口]` | 无窗口打开素材，所有客户端共享此进程中的副本，结束前请先调用 save_source_copy |
| `mcp-http <工程> agent [端口]` | 后台派发 delegate_scenes，执行可能产生模型费用 |
| `desktop-http <工程或素材> [端口]` | 启动桌面，为指定文档自动开启固定端口直连 |

后台模式不会注册开机自启。不要用后台和桌面两条路径同时写同一工程。仅绑定 IPv4 回环地址，检查 Host、Origin 和 Bearer 令牌。使用 Streamable HTTP 的 POST JSON 响应模式，通知返回 202，支持 DELETE 会话终止，不提供独立 GET 事件流。单次请求体上限 4 MiB，最多 64 个会话。超时后先重读状态再决定是否重试写入。

## 测试

构建 Release 后在仓库根目录运行 `python -B packaging/windows/http_smoke.py <测试FLA路径>`（需要 Python MCP SDK）。脚本使用临时副本，测试三个后台端点和两个真实桌面进程，不派发付费模型任务。原 stdio 测试使用 `packaging/windows/mcp_smoke.py`。

## 质量检查与预览

先读 `read_scene` 的 `revision`。用同一 `scene` 和 `revision` 调用 `check_animation_quality`，在场景相对时间上取含首尾的 9 个样本，报告完全离开镜头的对象、每秒超过 12 个非空白字符的台词和旁白。返回 `warnings` 总数、至多 40 项 `issues` 及 `truncated`。这是布局和语速提示，不会解码素材、判断遮挡或代替成片审查。

`preview_commands` 和 `preview_track_edits` 分别接受与 `apply_commands`、`apply_track_edits` 相同的参数，只在副本上执行并返回至多 64 项字段差异和修改后的质量提示。预览不锁定版本；如果提交前发生编辑，应重新读取并预览，不可跳过冲突。桌面聊天的修改在用户确认之前不写入，放弃后不采纳对应模型历史。外部 MCP 的直接写入工具仍按原权限运行，并不强制弹窗。
