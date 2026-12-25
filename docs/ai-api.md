# 声音 API 适配器（JSON v1）

文件 → 设置 → 模型与服务。在功能绑定区选择配音、抠图模型或转写服务，点「保存默认设置」后下次启动生效。左侧分类「API 服务」可添加、修改、删除。保存服务时也保存当前默认设置。服务名称唯一。Windows DPAPI 加密配置保存在 `%LOCALAPPDATA%/AnimationAgent/AI/services.dat`，不随工程分享。此说明取代早期设计中「仅预留 API」的描述。

## 平台与服务实例

右侧添加 API 服务，从下拉框选平台，填 Key，选择音色并保存。相同平台可用不同名称保存多个实例。切换模板会重置表单、清空密钥。`crates/app/data/api-platforms.json` 是编译时目录；服务保存独立工作流快照，更新目录不会自动改写旧实例。高级设置可编辑或导入单个 workflow，不是整份目录。

- 阿里云百炼北京：[配音](https://help.aliyun.com/zh/model-studio/qwen-tts-api)使用 qwen3-tts-flash；`response: "dashscope_wav"` 从 output.audio.url 取临时地址，仅通过 HTTPS 下载指定北京 OSS 主机的结果，不携带 API Key。[转写](https://help.aliyun.com/zh/model-studio/qwen-asr-api-reference)使用 qwen3-asr-flash，支持公网链接或 `allow_data_url: true` 将所选 WAV 编为 data URL。
- DeepSeek：[配音](https://api-docs.deepseek.com/guides/tts)可选 stella / tide；[转写](https://api-docs.deepseek.com/guides/asr)使用 `multipart_wav: true`，以 file 字段提交本地 16 位 PCM WAV，最长 120 秒，双声道只识别左声道。两个接口均不传模型 ID。
- 本客户端限制本地 WAV 为 7,000,000 字节，只检查大小与 RIFF/WAVE 标识，不自动转码。提交前确认目标服务和文件路径；链接和文件同时存在时优先文件。两家内置配音模板均不传语速。

## 自定义配音
选「自定义 · 配音」，输入 API 基址（含版本前缀，例如 `https://example.org/v1`）、密钥、模型 ID、音色。模板向 `/audio/speech` 提交 JSON 并要求直接返回 WAV。按服务商文档改字段。设为默认后，剧本单条及批量合成均使用此服务，批量一次确认，逐条调用。服务已处理的请求即使后续失败也可能计费。默认模板使用 API 配置中的音色，而不是人物的数字音色 ID。

## 编辑器 AI 队列

单句和批量配音、人物音色试听、转写与 MODNet 抠图共用主编辑器的串行队列，`infer.exe` 保持无界面。仅点击「开始处理」时已有的任务纳入该批次，后续新增的任务不会自动派发。未完成任务保存到 `%LOCALAPPDATA%/AnimationAgent/AI/queue-v1.dat`，不写入服务密钥；考虑到音频 URL 可能含临时凭据，使用当前用户 DPAPI 保护整个快照。重启后仅恢复为暂停，先核对中断项，再确认恢复和启动。最近 50 条记录和未取出的转写结果只存内存。缺省不启用旧 HTTP 配音，升级后如有需要应显式选择。离线时间戳编辑不依赖 ASR。详见[使用指南](../packaging/windows/help/08-services.md)。

## 转写
「自定义 · 轮询转写」示范先提交、再查询。将路径、字段与成功状态改为服务实际约定。设为默认转写后，在剧本或配音面板打开「录音转写与台词对齐」，输入服务可访问的音频 URL 或选择文件，加入底栏 AI 队列。开始处理时确认外发，完成后从队列打开结果编辑或复制。不会自动上传本地音频或改写剧本。提交后使用「预览分句与逐字时间」，逐句核对毫秒值，可选逐字高亮和当前对象对白，默认旁白。确认后从当前场景末尾追加，整批可一次撤销。WAV 会按句拆为工程录音，保留首尾和句间停顿；URL 不会被编辑器再次下载，需提供时长，只写文本和字幕。撤销不删除已生成的录音文件。

### 逐字时间戳

自定义转写服务可直接在 `text` 同层返回 `durationMs` 和 `characters`（如 `${steps.poll.body.text}`），也可在适配器 `output` 显式映射这三个字段。以下 JSON 也能从剧本或配音面板离线导入，或在已有配音片段的「字幕 · 自动生成与样式」中导入（时间相对片段开头）：

```json
{
  "text": "你好！",
  "durationMs": 900,
  "characters": [
    {"text":"你", "startMs":50, "endMs":290},
    {"text":"好", "startMs":430, "endMs":810}
  ]
}
```

按字顺序匹配，常见标点和空格不占时间项。单位为整数毫秒，左闭右开，不接受重叠、越界、缺字或文本不符。已有手动字幕优先。开启逐字高亮时预览/视频在发音期间用金色显示当前字，SRT 仍是分句纯文本。在「动作与运镜」里将触发字序设为 1 或更大，0 恢复原来的动作槽。

没有逐字数据的服务只提供文本。此时使用本地录音的停顿、发声时间和能量低谷估算；只有链接时按时长估算。这不是语音模型强制对齐，不保证重音、连读准确。可手工校正，或传入逐字结果。已有配音也可在字幕面板单独估算，不会再次上传。

## 适配器语法
支持导入 JSON。以下是返回嵌套 JSON 的单步示例：

```json
{
  "id": "transcribe-once",
  "steps": [{
    "id": "run", "method": "POST",
    "url": "${input.base}/transcribe",
    "headers": {"X-API-Key": "${env.API_KEY}"},
    "query": {"lang":"${input.language}"},
    "body": {"file_url":"${input.audio_url}"}
  }],
  "output": {"text":"${steps.run.body.result.transcript}"}
}
```

- `steps` 1–12 步，id 由字母数字和下划线组成。`needs` 为依赖 ID 数组。必须显式声明依赖；同层并行，整层结束再继续。无条件分支、任意脚本或动态插件。
- 支持 GET/POST/PUT/PATCH。仅 HTTPS 或本机 HTTP，所有请求必须与服务基址同源，不跟随重定向。`query` / `headers` 为字符串字典，`body` 为 JSON；单独占位符保留原 JSON 类型。URL 内插不做路径编码，建议用 query 传参数。密钥只能通过请求头 `${env.API_KEY}` 引用，它指向此服务的配置，不读取系统变量。无认证时移除该请求头。
- 公共输入 `input.base/model/voice`；配音另有 `text/speed/voiceType/volume/codec`，转写另有 `audio_url/language`。响应路径可使用数组下标，如 `${steps.run.body.items.0.text}`。
- `response` 默认 json；原始音频用 `audio`。最终 `output` 二选一：`text` 为文本；`audio` 为 Base64 字符串或原始音频步骤的 `${steps.run.body}`。音频格式限 WAV/MP3。
- `repeat_until` 仅用于 GET，格式见内置转写模板。只支持当前步骤的 `${steps.poll.body.status} == 'completed'` 形式；最多 120 次、间隔 1–60 秒。单次超时 90 秒，单响应最多 32 MB。请求失败不自动转其他服务。验证并保存仅检查配置，不代表已连接。

## 人物与旁白配音

在「制作工具 → 设定人物模型」中展开人物配音或旁白配音。默认跟随全局，也可以指定原有 HTTP、本地 CPU 模型、已保存的配音 API。API 模型由服务实例决定；同一服务可在不同人物上覆盖音色。想使用不同模型可分别建立服务。工程只记录服务引用及音色，不保存密钥。换机后需安装同一模型或建立同名服务。

人物的不同阶段共用配音设置。批量合成只处理当前场景未配音的非空对白与旁白，按服务和音色确认云端请求并回填原台词，单条合成可以覆盖已有录音。修改绑定不会自动重做已生成音频。删除绑定的服务后需重新选择，不会自动改用默认服务。


## AI11 异步视频生成

设置 → API 服务 → 自定义 · 异步视频生成。填写服务地址、模型、凭据，按真实供应商协议调整模板。模板不是已开通的服务。AI 队列 → 生成视频素材：选择服务、用途和提示词，加入队列，启动并确认外发。完成后从记录导入原工程；背景进入背景库，镜头和特效进入道具库，不自动覆盖现有镜头。

- 首步 POST 提交，`video_task.id_path` 指定响应任务 ID 路径。GET 步骤用 `${input.task_id}` 轮询，最终 `output.video` 指向下载 URL。可用 `${input.request_id}` 传幂等键。模板示例默认按 5 秒间隔、最多 120 次查询。
- 默认仅允许同源下载；可显式指定 `video_task.download_origin` 为额外的 HTTPS 来源（不带路径），不跟随重定向。接受最多 128 MiB 的 MP4。
- 取消仅停止本地等待，远端可能继续执行和计费。获得任务 ID 后重试复用该 ID；提交结果未知时不会自动重发付费请求，请先核对供应商后台。
