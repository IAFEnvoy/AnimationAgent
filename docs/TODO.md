# 待办与验收索引

## 动画助手

- [x] AI01 [流式会话和配置](agent.md)。多场景独立历史、思考回传、工具记录、取消、DPAPI 配置和自动压缩。
- [ ] AI02 增加可选的工程会话持久化、用量统计和更准确的上下文估算。

## 桌面模块

- [x] DLL01 [音频解码 cdylib](audio-abi.md)。固定 C ABI、按需加载、同目录部署、两版安装包及缺失模块测试。
- [x] DLL02 [初版七模块拆分](modules.md)。拆分编辑器、渲染、排版、工程、素材导入和 Agent，更新两版安装包。
- [x] DLL03 [六模块优化](modules.md)。渲染并入编辑器，普通画布共享目标纹理，网络与异步运行时集中到 Agent。
- [ ] DLL04 评估后台反馈和节点预览跨设备传输，验证窗口缩放、切换场景及长场景预热并发时的稳定性。

## 原项目还原

[详细审计](feature-audit.md)保留每项描述、证据与验收目标。下表是编号快照，状态变化时同步更新。优先处理旧坐标及剧本时间边界 PR12、SB03、SB05、SB15，再补录制和关键帧 SB12–14、AN22–23，之后核对 PR09 的场景续接和绘制顺序。

| 模块 | 部分实现 | 未实现 |
| --- | --- | --- |
| [PR](feature-audit.md#pr) | PR04、PR06、PR08、PR13、PR14 | PR05、PR09、PR12 |
| [AS](feature-audit.md#as) | AS09、AS10、AS11、AS12、AS14、AS16 | AS03、AS04、AS05、AS06、AS07、AS08、AS17、AS18、AS19 |
| [CH](feature-audit.md#ch) | CH02、CH06、CH08、CH10、CH12 | CH03、CH04、CH05、CH09、CH14 |
| [SC](feature-audit.md#sc) | SC04、SC11、SC13、SC16 | SC05、SC06、SC14、SC17 |
| [TX](feature-audit.md#tx) | TX02、TX04、TX06、TX08、TX10、TX11、TX15 | TX05、TX09、TX12、TX13 |
| [SB](feature-audit.md#sb) | SB02、SB03、SB05、SB06、SB08、SB10 | SB07、SB12、SB13、SB14、SB15、SB16 |
| [AC](feature-audit.md#ac) | AC01、AC03、AC05、AC07、AC08、AC09、AC10、AC12、AC16、AC17、AC18、AC20、AC21 | — |
| [AN](feature-audit.md#an) | AN10、AN11、AN17、AN21、AN24 | AN02、AN13、AN22、AN23 |
| [FX](feature-audit.md#fx) | — | — |
| [AU](feature-audit.md#au) | AU02、AU05、AU06、AU10、AU11 | AU03 |
| [EX](feature-audit.md#ex) | EX02、EX06、EX08、EX09、EX10、EX11 | EX03、EX04、EX05、EX07、EX12 |

## 原生扩展和跨模块工作

[自有扩展审计](feature-audit.md#animationagent-自有扩展)中 AA06、AA07、AA13 为部分实现。AA05 的原生冲突选择窗口仍需手工复测。AA07 需补更细粒度的轨道、素材编辑工具和画面反馈。

- [x] IM01 首批素材导入。验证素材选择、取消、场景放置、时间、重开和打包。见[导入指南](imports.md)。
- [x] IM02a [Animate 场景导入](imports.md#animate-stage)。多场景选择追加、可折叠的图层与文件夹树、嵌套实例、二维矩阵、注册点、镜像与剪切、透明度、区间显隐、传统补间、基础 AnimationCore 曲线、静态矩形与椭圆遮罩。复测 layer_order_with_orphans_and_cycles、xfl_editable_stages、stage_mask_hold_and_stacking、recursive_symbol_rejected 和私有样本 actual_stage。
- [ ] IM02b 收集真实多场景有动作 FLA 和 Animate 导出帧，比较补间、路径方向、复杂缓动、影片剪辑独立时钟、变换中心变化、换层、空帧和跳转。现有真实样本只有一帧。
- [x] IM02c1 [矢量与路径首版](imports.md#animate-vector)。多色轮廓、镂空、实线描边、线性与径向渐变、二次曲线二改、可对应轮廓的形状补间、动态矢量遮罩和单条引导路径。用 vector_stage_roundtrip 复测保存重开、不同边数补间、遮罩并集与空帧、倒拖、弧线中点和色标修改。
- [x] IM02c2 [高级 XFL 样例](imports.md#animate-advanced)。导入 MorphHint、MorphSegment 与两端控制点，支持可编辑对应段、提示点配对、轮廓分裂合并、虚线和点线、三类纹理笔刷近似、可换图的位图填充、元件与位图遮罩、引导层分支选择。复测 advanced_xfl_editable_roundtrip、hints_rotate_reversed_rings_and_pair_contours、zipped_fla_vector_morph_and_split 和 actual_stage。
- [ ] IM02c2a 对照真实 Animate 动画帧校准形状提示点、非顶点约束、多样式共享边、开放段拼接、缺失对应段时的分裂合并、沿路径朝向和中途变道。增加曲线内部交点识别、嵌套遮罩相交、文字字形遮罩、艺术笔刷和压力曲线，校准散点、排线、粗糙线及渐变色彩空间。
- [ ] IM02c2b 继续补跨帧变换中心、圆角、扇形、滤镜、颜色变换、混合、3D 和骨骼。
- [ ] IM02c3 优化高倍率缩放的曲线细节和多矢量遮罩缓存，补画布直接编辑、增删节点和色标、跨样式共享边联动与取景框自动扩展。
- [ ] IM02d 补富文本、字体替换、音轨及同步方式。研究可选的共享元件定义更新和重导入差异合并。旧二进制 FLA 需先另存 XFL，不执行脚本。
- [ ] IM03 SWF 显示列表、嵌套精灵、矢量与滤镜，PSD 分组蒙版、智能对象与混合模式。复杂效果需有明确降级提示及参考图对照。
- [ ] IM04 图集 JSON、SVG、Spine、DragonBones、Lottie、透明视频。按可获得样本和许可安排，Live2D、AE 先评估。
- [ ] IM05 补真实多版本 PSD、SWF 和 Animate 样本，保留动态图片有限循环次数，支持 ZIP 内散图按目录选取。
- [ ] QA01 收集有授权的身体分件、动作、口型、背景、道具和音效，制作双角色短片，分别验证手编、Agent 编排和素材重绑定。用户下载包仅本地验证。
- [ ] QA02 对照真实复杂 .anime 工程，覆盖旧 screenplays、组合排序、遮罩、跨平台字体、破碎与多特效叠加。保留[像素基线](../crates/app/data/calibration/README.md)并区分原版破碎与扩展飞散。
- [ ] QA03 验证外部 TTS、Agent 和两类 MCP 的端到端流程、并发场景隔离、差量合并后的素材引用。联网付费测试另行安排。
- [ ] FX01 跟踪[插件边界](effects/README.md)，长场景首次预热、检查点失效、嵌套图显存压力与跨工程更新冲突。跨轨联动目前使用显式导入。
- [ ] QA04 Windows 并行 GPU 测试偶发进程崩溃。一次与安装包验证并行的工作区测试在 vulkan-1.dll 1.4.313.0 报 0xc0000005（偏移 0x41fbc），单线程和默认并行重试通过。根因未确认。保留事件日志、适配器与驱动版本，对比分离运行、并发运行和共享实例的稳定性。串行对照命令为 `cargo test --workspace --locked --offline -- --test-threads=1`。
- [ ] PK01 保持两种 Windows 包的安装、导出、卸载冒烟测试。定制 FFmpeg 等需求稳定后再启动，按[设计稿](ffmpeg-design.md)验证体积、性能、依赖和分发许可。
