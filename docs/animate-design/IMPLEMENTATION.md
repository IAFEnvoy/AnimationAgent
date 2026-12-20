# 桌面工作区与素材编辑：实现及验收

## 使用

右上角切换动画制作、智能制作、素材编辑、视频剪辑、特效制作。拖动面板标签到停靠提示、其他标签组或画面中央；通过「窗口」找回关闭的面板。浮窗位于应用内部。工作区保存在 `%LOCALAPPDATA%\AnimationAgent\workspaces-v1.json`，不写入项目。五个预设是布局切换，主工程仍共用原时间轴。

「文件 → 编辑 FLA / XFL / AniCraft…」打开工作副本，也可选 XFL 目录。顶部在主工程和多个素材间切换。双击元件或舞台实例进入内部，使用局部时间轴、图层和属性编辑。修改共享元件会影响所有实例。新副本只能保存到不存在的 `.anicraft` 路径，不自动替换工程素材，也不能反向生成 FLA。请检查导入报告及画面，副本不保证保留全部 Animate 特性。

## 批量编辑

在右侧 Agent 区复制快照，按快照的实际 document、revision、frame 和对象 ID 生成计划，粘贴、检查并确认。示例（帧从 0 开始）：

```json
{"document":"替换为当前会话ID","revision":0,"frame":0,"edits":[{"op":"rename_layer","layer":1,"name":"人物"}]}
```

支持 rename_symbol、rename_layer、visible、key、transform、swap。每批 1–128 项，一次撤销。切换文档、编辑版本或当前帧后应重新生成计划。此入口不自动向模型发送素材，也不是聊天直接写入。

## 构建与回归

`cargo build --release --locked -p aa_editor -p animation-agent`。AniCraft 固定在 08ab8e5a1a36079f50d9495d9c62e12885091be3，通过 aa-animate-core 链接进现有编辑器，不额外启动 AniCraft 进程。Windows 的 aa_editor.dll 从 22,304,768 增至 53,614,080 字节；文件大小不代表常驻内存。素材会话按需创建，打开在后台执行，当前帧 CPU 渲染和副本保存仍同步执行。

`cargo test --locked -p animation-agent -p aa-animate-core --lib -- --test-threads=1`。本地源文件回归使用 AA_SOURCE_FIXTURES（Windows 分号分隔路径），运行 `cargo test --release --locked -p aa-animate-core --lib local_sources -- --ignored`。检查打开、渲染、改图层名、保存和回读，不作像素级保真断言。

古代男人物 FLA、对应 XFL、easing-tokens.fla 已通过。fla-viewer 的 binary-layers、binary-mx2004、binary-timeline、binary-v4、btnstrob 五个旧版样本在新编辑器返回不支持的 Flash 版本。原工程导入入口仍保留，但不保证这些样本可导入。
