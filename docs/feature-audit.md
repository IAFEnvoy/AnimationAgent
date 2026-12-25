# AnimationAgent 功能还原清单

本地扩展：[人物推荐、故事板、版本时间线、表情动作联动、舞台拖放、配乐闪避与字幕强调](production-editing.md)。不计入下方 FAA 对照总数。

本次按 FunnyAnimationAssitant Community Edition 的用户操作、文件格式和运行时行为核对。优先处理会改变旧工程画面、时间或数据的差异，然后补齐手动制作流程。**先看下表定位模块，再按固定编号追踪缺口。**

| 模块 | 已实现 | 部分实现 | 未实现 | 合计 |
| --- | ---: | ---: | ---: | ---: |
| [PR 工程、分集和场景](#pr) | 13 | 1 | 0 | 14 |
| [AS 素材库、元件和模板](#as) | 19 | 0 | 0 | 19 |
| [CH 人物、表情与演员](#ch) | 13 | 1 | 0 | 14 |
| [SC 布景、拾取与层级](#sc) | 16 | 1 | 0 | 17 |
| [TX 文字、灯光、画面特效与遮罩](#tx) | 14 | 2 | 0 | 16 |
| [SB 剧本流、槽位和动作编排](#sb) | 16 | 0 | 0 | 16 |
| [AC 剧本动作，按 ActionType 逐项核对](#ac) | 20 | 1 | 0 | 21 |
| [AN 动画工作台、关键帧与动作库](#an) | 24 | 0 | 0 | 24 |
| [FX 动态特效，按 DynamicEffectType 逐项核对](#fx) | 12 | 0 | 0 | 12 |
| [AU 配音、音频、字幕与配乐](#au) | 10 | 1 | 0 | 11 |
| [EX 视频导出与工作区](#ex) | 9 | 3 | 0 | 12 |
| **合计** | 166 | 10 | 0 | 176 |

### 如何读表

- **已实现**表示在本行范围内能找到可用的入口和处理逻辑。纯运行时功能按执行路径判断。未经逐像素验证的项目不承诺视觉一致。
- **部分实现**表示已有可用子集，仍缺参数、编辑步骤或明确的行为对照。只读已有字段不代表能手动创建同样的动作。
- **未实现**表示在当前源码中未找到相应的可操作路径。此时最后一列链接的是相邻模块或建议落点。
- 行数表示核对项数量。一个预设按钮和一套录制流程的工作量不同，不能直接换算成整体还原率。扩展功能另列，未把上游标注待开发的占位页、云端账号或付费服务纳入。
- 本轮依据当前工作树复核近期变化及两表编号，不代表重新实测全部 176 项。末列中的测试文件只覆盖相关行为，**验收栏是复测目标**，不代表每项都已人工操作。上游可见入口、类型声明与实际渲染行为有差异时，优先记录运行时行为。

[本轮操作入口与回归证据](audit-editing.md)记录 v1 坐标、拾取、剧本录制、动画参数与 GPU 像素检查。

### 基线与维护

上游以本机 `E:/Website/FunnyAnimationAssitant/src` 为准，package.json 版本 0.1.0，目录无 Git 元数据。上游列均为该目录下的相对路径，方便在本地快照中检索。[上游仓库](https://github.com/wormsun/FunnyAnimationAssitant) 的在线版本可能变化。右侧链接指向本仓库 [crates/app/src](../crates/app/src)。

后续补齐时保留原编号，新增行取该模块下一个编号。更新状态、缺口、证据和汇总计数，记录新测试名或手工复现步骤。涉及旧工程的改动，应在副本上完成导入、修改、保存、重开和回放。涉及渲染时还要对比预览与导出。

### 从旧工程字段定位功能

上游 `types/sceneObject.ts` 定义的 11 种 SceneObjectType 对应下表。一个类型可以涉及素材、运行时和编辑器三条路径，索引不重复计数。

| 对象类型 | 重点核对项 |
| --- | --- |
| `background` | AS01、AS10、PR12 |
| `audio` | AS12、AC08、AU07–AU09 |
| `prop` | AS01、AS11、PR12 |
| `text` | TX01–TX06、AC12–AC13、AC18 |
| `camera` | SC16、SB13、SB15、AC14、AC19–AC21 |
| `light` | TX07–TX09、AC10、AC17 |
| `screen_effect` | TX10–TX13、AC09、AC16 |
| `composite` | CH01、SC06、SC10–SC14、AC01、AC05、FX12 |
| `symbol` | AS13–AS14、AC11 |
| `expression` | CH07–CH09、CH12、TX16、AU06 |
| `mask` | SC17、TX14–TX15、AC06 |

### 建议优先顺序

| 先后 | 编号 | 首个可验收结果 |
| --- | --- | --- |
| 1 | PR12、SB03、SB05、SB15 | 对照旧坐标、长句分槽和同槽多动作，比较首帧、槽边界、段末及回跳结果 |
| 2 | SB12–SB14、AN22–AN23 | 画布录制和关键帧编辑只改目标动作，取消编辑后初始布景不变 |
| 3 | PR09、SC13–SC14、AC01、AC05 | 续接场景后保持层级、世界坐标与绘制顺序，退场对象不再出现 |
| 4 | CH03–CH06、AS18 | 从配置导入人物，跨人物复制动作，按选区保存模板并重新实例化 |
| 5 | TX11–TX13、AC09–AC10、AC16–AC17 | 复杂光源、跟随孔洞及转场在预览和导出中一致 |
| 6 | AU02、AU06、EX03–EX07 | 验证长对白同步、可配置字幕、编码选项及取消后文件完整性 |

<a id="pr"></a>

## PR 工程、分集和场景

| 编号 | 功能 | 状态 | 当前边界或验收目标 | 上游 src | 本地实现、测试或落点 |
| --- | --- | --- | --- | --- | --- |
| PR01 | 新建、打开、保存、关闭 | 已实现 | 首次保存后重开，名称和场景仍在 | `components/TopMenuBar.vue` | [panels](../crates/app/src/desktop/panels.rs) · [desktop](../crates/app/src/desktop/mod.rs) |
| PR02 | 工程名、分辨率和帧率 | 已实现 | 修改设置后核对导出尺寸和帧率 | `components/ProjectSettingsModal.vue` | [object](../crates/app/src/desktop/inspector/object.rs) |
| PR03 | 空闲自动保存与退出保护 | 已实现 | 默认保留恢复快照，可选空闲写回；标题星号，关闭前确认，保存失败不退出 | `composables/useAutoSave.ts` | [desktop](../crates/app/src/desktop/mod.rs) |
| PR04 | 工程目录入口与文件选择 | 已实现 | 工程面板扫描目录并选择候选工程；欢迎页仍只选文件。 | `views/ProjectHomePage.vue` | [desktop](../crates/app/src/desktop/mod.rs) |
| PR05 | 工程内文件树与缩略图浏览 | 已实现 | 文件树、媒体筛选、图片缩略图，音视频不生成缩略图。 | `components/FileBrowserDialog.vue` | [desktop](../crates/app/src/desktop/mod.rs) |
| PR06 | 分集管理 | 已实现 | 分集切换、改名、删除确认及保护。 | `views/ProjectHomePage.vue` | [panels](../crates/app/src/desktop/panels.rs) |
| PR07 | 空白场景、改名、排序与删除 | 已实现 | 重开后核对顺序及删除结果 | `components/screenplay/SceneContainerHeader.vue` | [panels](../crates/app/src/desktop/panels.rs) · [document](../crates/app/src/project/document.rs) |
| PR08 | 复制场景 | 已实现 | 可选择仅复制初始布景或复制整场。 | `components/screenplay/SceneCreationDialog.vue` | [document](../crates/app/src/project/document.rs) |
| PR09 | 续接上场结束状态 | 已实现 | 采样上场末帧并清除退场子树、无效遮罩与动作，不续接媒体时钟。 | `components/screenplay/SceneCreationDialog.vue` | [document](../crates/app/src/project/document.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| PR10 | 撤销、重做 | 已实现 | 验证撤销本地改动时保留其他场景的远端提交 | `composables/useUndoRedo.ts` | [document](../crates/app/src/project/document.rs) · [panels](../crates/app/src/desktop/panels.rs) |
| PR11 | FAA工程文件导入与旧 screenplays 同步 | 已实现 | 支持 FAA工程文件（`.anime`）导入和旧表同步；双表并存优先旧表，转存 `.aaproj`，不提供旧版导出。 | `types/project.ts` | [editor](../crates/app/src/project/editor.rs) · [document](../crates/app/src/project/document.rs) · [tests/project](../crates/app/src/tests/project.rs) |
| PR12 | v1左上角坐标转中心坐标 | 已实现 | 读取 1.x FAA 工程时转换道具、背景及定位/补间已给出的坐标；保留源文件，旧表优先，转存重开不重复偏移。 | `utils/coordinateMigration.ts` | [editor](../crates/app/src/project/editor.rs) · [document](../crates/app/src/project/document.rs) |
| PR13 | 跨目录素材与扩展字段 | 部分实现 | 跨目录另存、素材移走后解包及扩展字段保留已回归。重定位已做，验证上游忽略剪切、静音和飞散扩展后的结果 | `utils/fileSystem.ts` | [document](../crates/app/src/project/document.rs) · [package](../crates/app/src/project/package.rs) · [tests/storage](../crates/app/src/tests/storage.rs) |
| PR14 | 分集卡片与工程概览 | 已实现 | 分集卡片与场景数量摘要。 | `components/ProjectInfoCard.vue` | [panels](../crates/app/src/desktop/panels.rs) |

<a id="as"></a>

## AS 素材库、元件和模板

| 编号 | 功能 | 状态 | 当前边界或验收目标 | 上游 src | 本地实现、测试或落点 |
| --- | --- | --- | --- | --- | --- |
| AS01 | 道具、背景、表情、音效多文件导入 | 已实现 | 按类别导入图片和音频并放入场景 | `views/AssetManagerPage.vue` | [assets](../crates/app/src/desktop/assets.rs) · [document](../crates/app/src/project/document.rs) |
| AS02 | 名称和已有标签搜索 | 已实现 | 输入标签和部分名称可定位素材 | `components/AssetBrowser.vue` | [assets](../crates/app/src/desktop/assets.rs) |
| AS03 | 标签编辑与已有标签推荐 | 已实现 | 编辑、去重与复用标签。 | `components/common/TagSelectDialog.vue` | [assets](../crates/app/src/desktop/assets.rs) · [library](../crates/app/src/desktop/library.rs) |
| AS04 | 分类筛选和创建时间排序 | 已实现 | 类型、性别过滤和新旧排序。 | `components/BackgroundManager.vue` | [assets](../crates/app/src/desktop/assets.rs) |
| AS05 | 目录批量识别与预览 | 已实现 | 目录扫描、静态图和序列分组预览。 | `components/AssetImportDialog.vue` | [assets](../crates/app/src/desktop/assets.rs) · [document](../crates/app/src/project/document.rs) |
| AS06 | 表情专用目录导入 | 已实现 | 表情目录批量设置性别、混合与默认帧。 | `components/ExpressionImportDialog.vue` | [assets](../crates/app/src/desktop/assets.rs) · [library](../crates/app/src/desktop/library.rs) |
| AS07 | 音效目录批量配置 | 已实现 | 音效导入列表与统一标签。 | `components/SoundImportDialog.vue` | [assets](../crates/app/src/desktop/assets.rs) |
| AS08 | 素材卡片缩略图缓存 | 已实现 | 缩略图持久缓存，替换文件后重新生成。 | `utils/ThumbnailManager.ts` | [assets](../crates/app/src/desktop/assets.rs) |
| AS09 | 素材删除与批量管理 | 已实现 | 全选、反选、引用保护和批量删除反馈。 | `components/PropManager.vue` | [assets](../crates/app/src/desktop/assets.rs) · [library](../crates/app/src/desktop/library.rs) |
| AS10 | 背景静态图与序列帧 | 已实现 | 独立静止图、序列与按住预览。 | `components/BackgroundEditorModal.vue` | [library](../crates/app/src/desktop/library.rs) · [render](../crates/app/src/render/mod.rs) |
| AS11 | 道具静态图与序列帧 | 已实现 | 独立封面、默认帧和播放预览。 | `components/PropEditorModal.vue` | [library](../crates/app/src/desktop/library.rs) · [render](../crates/app/src/render/mod.rs) |
| AS12 | 音效元数据及试听 | 已实现 | 时长、元数据编辑及试听。 | `components/SoundEditorModal.vue` | [assets](../crates/app/src/desktop/assets.rs) · [library](../crates/app/src/desktop/library.rs) |
| AS13 | 元件多素材与当前素材 | 已实现 | 添加图片、序列并切换当前素材 | `components/SymbolMaterialManagerDialog.vue` | [library](../crates/app/src/desktop/library.rs) · [object](../crates/app/src/desktop/inspector/object.rs) · [render](../crates/app/src/render/mod.rs) |
| AS14 | 元件批量编辑与预览 | 已实现 | 批量删除、静止图与按住预览。 | `components/SymbolMaterialManagerDialog.vue` | [library](../crates/app/src/desktop/library.rs) |
| AS15 | 场景存为模板并实例化 | 已实现 | 再次插入后内部ID及引用指向新副本 | `utils/sceneTemplateEngine.ts` | [assets](../crates/app/src/desktop/assets.rs) · [document](../crates/app/src/project/document.rs) |
| AS16 | 场景模板独立管理 | 已实现 | 模板编辑、标签与预览图。 | `components/SceneTemplateEditor.vue` | [assets](../crates/app/src/desktop/assets.rs) · [document](../crates/app/src/project/document.rs) |
| AS17 | 实例化前模板预览 | 已实现 | 预览确认后实例化，取消不改场景。 | `components/SceneTemplatePreviewDialog.vue` | [assets](../crates/app/src/desktop/assets.rs) |
| AS18 | 选择部分对象存为模板 | 已实现 | 父子联动选择、保留内部引用及实例化重映射。 | `components/SaveTemplateDialog.vue` | [assets](../crates/app/src/desktop/assets.rs) |
| AS19 | 按时长自动分类音频 | 已实现 | 拖放与文件选择共享批量导入预览，超过 20 秒默认配乐，否则音效；可手动覆盖。 | `components/SoundImportDialog.vue` | [assets](../crates/app/src/desktop/assets.rs) |

<a id="ch"></a>

## CH 人物、表情与演员

| 编号 | 功能 | 状态 | 当前边界或验收目标 | 上游 src | 本地实现、测试或落点 |
| --- | --- | --- | --- | --- | --- |
| CH01 | 组合转人物与再次实例化 | 已实现 | 验证子层、渲染链与动画目标重映射 | `components/CompositeCharacterEditor.vue` | [library](../crates/app/src/desktop/library.rs) · [document](../crates/app/src/project/document.rs) · [tests/project](../crates/app/src/tests/project.rs) |
| CH02 | 人物独立编辑与预览 | 已实现 | 独立模型草稿、性别、部件、时间点预览及封面。 | `components/CompositeCharacterEditor.vue` | [library](../crates/app/src/desktop/library.rs) · [assets](../crates/app/src/desktop/assets.rs) |
| CH03 | 外部人物配置导入 | 部分实现 | 无版本扁平分件、裁边注册点、URI 和帧排序已回归。支持 ver2+ 树形配置和关联图片校验，新增 ver1 树和简化图层转换，待真实旧包复核。 | `utils/configImporter.ts` | [library](../crates/app/src/desktop/library.rs) · [document](../crates/app/src/project/document.rs) |
| CH04 | 跨人物复制结构和动画 | 已实现 | 选择来源、映射预览、复制动画或重建骨架。 | `components/CompositeCharacterEditor.vue` | [library](../crates/app/src/desktop/library.rs) |
| CH05 | 跨人物复制时的匹配与跳过报告 | 已实现 | 显示未匹配部件、跳过轨道与覆盖范围。 | `components/character-editor/dialogs/CharacterSyncPreviewDialog.vue` | [library](../crates/app/src/desktop/library.rs) · [document](../crates/app/src/project/document.rs) |
| CH06 | 部件命名诊断 | 已实现 | 推荐名诊断、重名定位与别名修正。 | `components/character-editor/NamingCheckPanel.vue` | [motion](../crates/app/src/desktop/motion/mod.rs) |
| CH07 | 表情默认帧、说话帧及帧率 | 已实现 | 静止和有声区间切换对应帧 | `components/ExpressionEditorModal.vue` | [library](../crates/app/src/desktop/library.rs) · [render](../crates/app/src/render/mod.rs) |
| CH08 | 表情锚点、镜像与缩放 | 已实现 | 拖动表情锚点、镜像缩放、居中及原尺寸对齐。 | `components/ExpressionAnchorCanvas.vue` | [library](../crates/app/src/desktop/library.rs) · [frame](../crates/app/src/render/frame.rs) |
| CH09 | 按住模拟说话 | 已实现 | 按住模拟说话，松开恢复。 | `components/ExpressionPreview.vue` | [library](../crates/app/src/desktop/library.rs) |
| CH10 | 演员创建、名称、别名与音色 | 已实现 | 创建、改名、绑定音色及全工程引用删除保护。 | `components/screenplay/ActorConfigDialog.vue` | [library](../crates/app/src/desktop/library.rs) |
| CH11 | 演员入场与对白选角 | 已实现 | 选择场景中的说话对象并绑定台词 | `components/screenplay/InstanceSelectorDialog.vue` | [library](../crates/app/src/desktop/library.rs) · [script](../crates/app/src/desktop/inspector/script.rs) |
| CH12 | 表情选择与状态切换 | 已实现 | 人物面板对白缩略图筛选，测试实例隔离和恢复。 | `components/screenplay/ExpressionSelectorDialog.vue` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| CH13 | 旁白音色和语速 | 已实现 | 单独配置后用于旁白合成 | `components/screenplay/NarratorConfigDialog.vue` | [library](../crates/app/src/desktop/library.rs) · [media](../crates/app/src/engine/media.rs) |
| CH14 | 音色检索、性别过滤与试听 | 已实现 | 按名称、ID、性别过滤及后台合成试听；无性别数据时显示未标注。 | `components/screenplay/VoiceSelectorPanel.vue` | [服务选项](../crates/app/src/desktop/models.rs) · [人物](../crates/app/src/desktop/library.rs) |

<a id="sc"></a>

## SC 布景、拾取与层级

| 编号 | 功能 | 状态 | 当前边界或验收目标 | 上游 src | 本地实现、测试或落点 |
| --- | --- | --- | --- | --- | --- |
| SC01 | 图层选中、显隐和层级值 | 已实现 | 画布和图层列表双向选择并更新绘制顺序 | `components/SceneObjectList.vue` | [panels](../crates/app/src/desktop/panels.rs) · [object](../crates/app/src/desktop/inspector/object.rs) |
| SC02 | 复制组合与删除引用 | 已实现 | 复制嵌套组后编辑副本不改变原组 | `components/SceneObjectList.vue` | [document](../crates/app/src/project/document.rs) · [tests/transforms](../crates/app/src/tests/transforms.rs) |
| SC03 | 画布缩放、适配与平移 | 已实现 | 滚轮和按钮缩放，中键平移并复位 | `components/ZoomControls.vue` | [canvas](../crates/app/src/desktop/canvas.rs) |
| SC04 | 对象拾取 | 部分实现 | 新增文字底色、内边距与圆角拾取。位图、矢量、文字透明像素、直接和组合遮罩参与拾取；支持右键列表与 Alt 单击循环。未按任意 GPU 滤镜的最终像素拾取。 | `composables/useScenePicking.ts` | [canvas](../crates/app/src/desktop/canvas.rs) |
| SC05 | 穿透管理 | 已实现 | 编辑态穿透列表支持选中、恢复及沿用原隐藏操作，不改变成片。 | `components/PassThroughPanel.vue` | [canvas](../crates/app/src/desktop/canvas.rs) |
| SC06 | 组合锁定与深入选择 | 已实现 | 锁定组合后点击成员选择整组，Shift 点击深入；仅本次编辑有效。 | `types/sceneObject.ts` | [canvas](../crates/app/src/desktop/canvas.rs) · [panels](../crates/app/src/desktop/panels.rs) |
| SC07 | 拖动、角点缩放、旋转及微调 | 已实现 | 核对父级旋转缩放后的方向键位移和角度吸附 | `core/SimpleGizmo.ts` | [canvas](../crates/app/src/desktop/canvas.rs) · [desktop](../crates/app/src/desktop/mod.rs) |
| SC08 | 改轴保持姿态 | 已实现 | 布景及分裂关键帧换轴前后世界坐标一致 | `core/TransformPivotCompensation.ts` | [canvas](../crates/app/src/desktop/canvas.rs) · [motion](../crates/app/src/desktop/motion/mod.rs) · [tests/transforms](../crates/app/src/tests/transforms.rs) |
| SC09 | 多选、对齐与平均分布 | 已实现 | 支持同父级组合，拒绝父子混选造成的重复移动 | `components/SetupEditor.vue` | [workbench](../crates/app/src/desktop/workbench.rs) · [panels](../crates/app/src/desktop/panels.rs) · [tests/transforms](../crates/app/src/tests/transforms.rs) |
| SC10 | 组合、解组与换父级 | 已实现 | 保留布景世界矩阵，拒绝环和奇异父级 | `utils/compositeTransform.ts` | [document](../crates/app/src/project/document.rs) · [tests/transforms](../crates/app/src/tests/transforms.rs) |
| SC11 | 成组模式与批量管理 | 已实现 | 可独立进入成组选择模式，点击增减成员，确认或取消。 | `components/GroupingModePanel.vue` | [panels](../crates/app/src/desktop/panels.rs) · [document](../crates/app/src/project/document.rs) |
| SC12 | 实体组合与联合组合 | 已实现 | 分别核对整组离屏和成员跨层绘制 | `core/CompositeRenderTarget.ts` | [frame](../crates/app/src/render/frame.rs) · [timeline](../crates/app/src/engine/timeline.rs) · [tests/render](../crates/app/src/tests/render.rs) |
| SC13 | 自定义渲染链 | 已实现 | 同域重排及异常渲染链修复。 | `utils/renderChainManager.ts` | [timeline](../crates/app/src/engine/timeline.rs) · [document](../crates/app/src/project/document.rs) |
| SC14 | 真实渲染顺序检查 | 已实现 | 展示求值后绘制顺序和分组层次，不代表逐像素可见性。 | `components/SceneRenderChainDialog.vue` | [panels](../crates/app/src/desktop/panels.rs) |
| SC15 | 实例别名 | 已实现 | 支持别名编辑及动作寻址 | `components/InstanceAliasDialog.vue` | [motion](../crates/app/src/desktop/motion/mod.rs) |
| SC16 | 摄像机初始构图 | 已实现 | 初始取景小地图、边界坐标、点击定位、框选全部及重置。 | `components/CameraInspector.vue` | [object](../crates/app/src/desktop/inspector/object.rs) · [transform](../crates/app/src/render/transform.rs) |
| SC17 | 图层被遮罩提示 | 已实现 | 遮罩关系提示、定位并展开祖先路径。 | `components/SceneObjectList.vue` | [panels](../crates/app/src/desktop/panels.rs) |

<a id="tx"></a>

## TX 文字、灯光、画面特效与遮罩

| 编号 | 功能 | 状态 | 当前边界或验收目标 | 上游 src | 本地实现、测试或落点 |
| --- | --- | --- | --- | --- | --- |
| TX01 | 文本、字体、粗斜体与对齐 | 已实现 | 验证系统字体、字号、字形及对齐 | `components/ObjectPropertiesPanel.vue` | [object](../crates/app/src/desktop/inspector/object.rs) · [typography](../crates/app/src/render/typography.rs) |
| TX02 | 换行、竖排、字距与行高 | 部分实现 | 竖排列高亮按字素原位置定位，三款内置字体已回归。按字素簇竖排，支持右起分列、显式/自动换列、字距和常用竖排标点。已启用 vert/vrt2 与双位数字合排，待上游多字体对照。 | `utils/textUtils.ts` | [typography](../crates/app/src/render/typography.rs) · [object](../crates/app/src/desktop/inspector/object.rs) |
| TX03 | 渐变文字和圆角底色 | 已实现 | 多色标和角度，底色含内边距、圆角与透明度 | `components/ObjectPropertiesPanel.vue` | [typography](../crates/app/src/render/typography.rs) · [frame](../crates/app/src/render/frame.rs) |
| TX04 | 描边与投影 | 已实现 | 投影距离和模糊可调整，仅模糊阴影覆盖，实测文字与描边边缘。 | `components/ObjectPropertiesPanel.vue` | [typography](../crates/app/src/render/typography.rs) · [object](../crates/app/src/desktop/inspector/object.rs) |
| TX05 | 常用字号预设 | 已实现 | 对象和文字动作可直接选择 12–144 常用字号，也可连续调整。 | `utils/textStylePresets.ts` | [object](../crates/app/src/desktop/inspector/object.rs) |
| TX06 | 打字机显现 | 已实现 | 按字素簇显现，支持组合字符、表情、竖排、停止与重播。 | `core/TextRevealController.ts` | [render](../crates/app/src/render/mod.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| TX07 | 环境、点光与锥形光 | 已实现 | 验证受光开关、光色、半径、锥角和边缘 | `core/filters/LightingFilter.ts` | [frame](../crates/app/src/render/frame.rs) · [render/scene.wgsl](../crates/app/src/render/scene.wgsl) · [object](../crates/app/src/desktop/inspector/object.rs) |
| TX08 | 光源闪烁及多光合成 | 已实现 | 最多 8 个局部光源，GPU 像素测试覆盖衰减、闪烁、多光与免光。 | `utils/lightRuntime.ts` | [frame](../crates/app/src/render/frame.rs) · [render/scene.wgsl](../crates/app/src/render/scene.wgsl) |
| TX09 | 灯光预设库 | 已实现 | 插入菜单和属性共用暖色点光、冷色环境、烛光和聚光预设。 | `utils/lightPresets.ts` | [object](../crates/app/src/desktop/inspector/object.rs) |
| TX10 | 黑幕、眼睛开合和中心孔洞 | 已实现 | 属性可应用黑幕、眼睛开合、中心孔洞，舞台实时显示。 | `components/ScreenEffectPickerDialog.vue` | [object](../crates/app/src/desktop/inspector/object.rs) · [frame](../crates/app/src/render/frame.rs) |
| TX11 | 圆、横椭圆、纵椭圆、矩形与羽化 | 已实现 | 补纵椭圆，按片元导数计算像素羽化，零尺寸闭合，GPU 检查锐边及柔边。 | `utils/screenEffectRenderer.ts` | [frame](../crates/app/src/render/frame.rs) · [render/scene.wgsl](../crates/app/src/render/scene.wgsl) |
| TX12 | 画面特效绑定目标与偏移 | 已实现 | 按绑定对象最终世界坐标和偏移定位，扣除相机中心，覆盖嵌套与运镜。 | `types/sceneObject.ts` | [frame](../crates/app/src/render/frame.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| TX13 | 画面光斑混合与衰减 | 已实现 | 新增 ADD、SCREEN 混合管线，GPU 验证线性、二次、平滑衰减。 | `utils/screenEffectRenderer.ts` | [render/scene.wgsl](../crates/app/src/render/scene.wgsl) · [frame](../crates/app/src/render/frame.rs) |
| TX14 | 矩形与椭圆遮罩 | 已实现 | 编辑尺寸和目标，验证移动、叠加交集与回跳 | `core/maskRenderer.ts` | [object](../crates/app/src/desktop/inspector/object.rs) · [frame](../crates/app/src/render/frame.rs) · [tests/render](../crates/app/src/tests/render.rs) |
| TX15 | 遮罩目标管理 | 部分实现 | 嵌套 XFL 轮廓按当前层级合并，正反向跳帧、像素与拾取已回归。布景和动作检查目标，运行时按当前层级重算有效性，跨隔离组暂时失效，回跳或同组后恢复；保留 XFL 遮罩层作用域，失效目标可查看原因。复杂历史仍需对照。 | `components/animation-workbench/MaskTargetsSection.vue` | [object](../crates/app/src/desktop/inspector/object.rs) · [script](../crates/app/src/desktop/inspector/script.rs) |
| TX16 | 普通混合与正片叠底 | 已实现 | 核对半透明前景与彩色背景的混色 | `components/ExpressionEditorModal.vue` | [render](../crates/app/src/render/mod.rs) · [render/scene.wgsl](../crates/app/src/render/scene.wgsl) · [tests/render](../crates/app/src/tests/render.rs) |

<a id="sb"></a>

## SB 剧本流、槽位和动作编排

| 编号 | 功能 | 状态 | 当前边界或验收目标 | 上游 src | 本地实现、测试或落点 |
| --- | --- | --- | --- | --- | --- |
| SB01 | 对白、旁白与演出段 | 已实现 | 增删、上移下移、台词及演出时长编辑 | `components/screenplay/ScreenplayStream.vue` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline_panel](../crates/app/src/desktop/timeline_panel.rs) |
| SB02 | 跨场景剧本流 | 已实现 | 剧本栏展开整集，按场折叠并显示段数，点击跳到对应场和段首。 | `components/screenplay/SceneContainerHeader.vue` | [panels](../crates/app/src/desktop/panels.rs) · [timeline_panel](../crates/app/src/desktop/timeline_panel.rs) |
| SB03 | 分句、字幕和前后留白槽 | 已实现 | 强弱标点断句、长句阈值、UTF-16 权重和首尾留白已接入；旧动作保留原槽位，见[字幕规则](subtitles.md)。 | `utils/slotUtils.ts` | [timeline](../crates/app/src/engine/timeline.rs) |
| SB04 | 起始槽、跨度和缓动 | 已实现 | 验证跨槽持续动作起止及进度 | `components/ActionInspector.vue` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| SB05 | 同槽执行顺序 | 已实现 | 同槽兼容顺序、手动改序及恢复默认；音频同一触发时刻复用动作排序。 | `utils/actionOrder.ts` | [timeline](../crates/app/src/engine/timeline.rs) · [script](../crates/app/src/desktop/inspector/script.rs) |
| SB06 | 动作时间条与参考台词 | 已实现 | 提供参考台词、拖动槽条和右端拉伸；出生动作锁槽，按字触发时禁用槽条拖动。 | `components/ActionSequencer.vue` | [timeline_panel](../crates/app/src/desktop/timeline_panel.rs) · [script](../crates/app/src/desktop/inspector/script.rs) |
| SB07 | 按对象筛选与组合折叠 | 已实现 | 活跃、选中及自定义对象筛选，组合折叠，确认后仅清除当前显示的动作。 | `components/ActionSequencer.vue` | [timeline_panel](../crates/app/src/desktop/timeline_panel.rs) |
| SB08 | 编排预览对话框 | 已实现 | 动作草稿隔离预览、重置、确认及冲突拒绝；音频沿用原片段。 | `components/ActionPreviewDialog.vue` | [playback](../crates/app/src/desktop/playback.rs) · [timeline_panel](../crates/app/src/desktop/timeline_panel.rs) |
| SB09 | 布景与演出模式切换 | 已实现 | 验证回到布景不会把播放姿态写入初值 | `components/SceneEditMode.vue` | [timeline_panel](../crates/app/src/desktop/timeline_panel.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| SB10 | 单场预览与整集连续预览 | 已实现 | 控制菜单可仅播本场或按原方式连续播放。 | `components/screenplay/ScenePreviewDialog.vue` | [playback](../crates/app/src/desktop/playback.rs) · [timeline_panel](../crates/app/src/desktop/timeline_panel.rs) |
| SB11 | 播放、暂停、回到开头与定位 | 已实现 | 跳转后核对画面及声音起点 | `components/screenplay/ScenePlayer.vue` | [playback](../crates/app/src/desktop/playback.rs) · [timeline_panel](../crates/app/src/desktop/timeline_panel.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| SB12 | 画布操作录制成剧本动作 | 已实现 | 录制模式下画布移动、旋转及缩放写入选中片段的瞬时/补间动作，初始布景不变。 | `components/ActionEditor.vue` | [canvas](../crates/app/src/desktop/canvas.rs) · [script](../crates/app/src/desktop/inspector/script.rs) |
| SB13 | 相机切镜与运镜录制 | 已实现 | 录制模式取消对象选择后，在属性调整镜头位置与变焦，生成切镜或运镜。 | `components/ActionEditor.vue` | [canvas](../crates/app/src/desktop/canvas.rs) · [script](../crates/app/src/desktop/inspector/script.rs) |
| SB14 | 属性差异录制 | 已实现 | 灯光、转场、文字属性仅记录变化字段，同槽同目标重复调整合并到录制动作。 | `components/ActionEditor.vue` | [object](../crates/app/src/desktop/inspector/object.rs) · [script](../crates/app/src/desktop/inspector/script.rs) |
| SB15 | 同槽镜头冲突约束 | 已实现 | 编辑时检查重叠槽范围；允许切镜和运镜并存，震屏可叠加非震屏镜头，禁止重复震屏及跟随冲突。 | `utils/cameraActionRules.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| SB16 | 单个剧本段隔离播放 | 已实现 | 控制菜单可仅播选中片段，从段首求值并在段末停止。 | `components/screenplay/ScenePlayer.vue` | [playback](../crates/app/src/desktop/playback.rs) |

<a id="ac"></a>

## AC 剧本动作，按 ActionType 逐项核对

| 编号 | 功能 | 状态 | 当前边界或验收目标 | 上游 src | 本地实现、测试或落点 |
| --- | --- | --- | --- | --- | --- |
| AC01 | `set_scene_structure` | 部分实现 | 临时组合支持同段嵌套改组、世界变换保持及逆序还原。支持换父级、已有组合成组解组、动作内新建临时组合和防循环检查。复杂嵌套历史仍需对照。 | `utils/setSceneStructureAction.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC02 | `set_transform` | 已实现 | 设置位移、旋转、缩放、透明度后立即生效 | `components/ActionInspector.vue` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC03 | `set_visual` | 已实现 | 可编辑显隐、水平镜像及 zIndex。 | `components/ActionInspector.vue` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC04 | `set_lifecycle` | 已实现 | 检查出生、消失和段末自动退场 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC05 | `set_composite` | 已实现 | 支持实体/联合切换及同层级成员绘制顺序调整、恢复。 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC06 | `set_mask` | 已实现 | 可换形状、尺寸和目标列表 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC07 | `set_anim` | 已实现 | 支持沿用、强制循环、单次播放，序列帧也遵从覆盖；同名播放以后者为准。 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC08 | `set_audio` | 已实现 | 播放、停止、暂停、继续可附带音量、循环和淡入淡出毫秒数。 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [media](../crates/app/src/engine/media.rs) |
| AC09 | `set_screen_effect` | 已实现 | 面板提供颜色、形状、开合、尺寸、中心、羽化、绑定、偏移及光斑混合。 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC10 | `set_light` | 已实现 | 可设置光色、半径、方向、开角、强度、闪烁与边缘柔化。 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC11 | `set_material` | 已实现 | 从元件列表选择并切换当前素材 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC12 | `set_text` | 已实现 | 可切换文字内容、字体、方向、对齐、字距、行高、描边、投影和字重。 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC13 | `set_text_reveal` | 已实现 | 验证开始显现和立即显示全文 | `core/TextRevealController.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) · [render](../crates/app/src/render/mod.rs) |
| AC14 | `camera_cut` | 已实现 | 验证切镜时机、中心及变焦 | `components/CameraInspector.vue` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC15 | `tween_transform` | 已实现 | 起点终点、跨槽插值与缓动可调 | `components/ActionInspector.vue` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC16 | `tween_screen_effect` | 已实现 | 尺寸、中心、偏移、颜色、羽化和开合按时间插值，稀疏参数按默认值起步。 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC17 | `tween_light` | 已实现 | 灯光颜色、强度、半径、角度、柔化及闪烁插值。 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC18 | `tween_text` | 已实现 | 支持字色、字号、字距、描边色及宽度插值。 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC19 | `camera_move` | 已实现 | 跨槽调整中心和缩放，核对首尾位置 | `components/CameraInspector.vue` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC20 | `camera_shake` | 已实现 | 面板可开关衰减，保留强度与频率。 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC21 | `camera_follow` | 已实现 | 嵌套目标和别名跟随、偏移、变焦、平滑入场和段末姿态保持。 | `utils/cameraActionRules.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |

<a id="an"></a>

## AN 动画工作台、关键帧与动作库

| 编号 | 功能 | 状态 | 当前边界或验收目标 | 上游 src | 本地实现、测试或落点 |
| --- | --- | --- | --- | --- | --- |
| AN01 | 新建、命名、删除与初始播放 | 已实现 | 保存后重开，验证进场触发 | `components/animation-workbench/AnimationListPanel.vue` | [motion](../crates/app/src/desktop/motion/mod.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AN02 | 复制整套动画 | 已实现 | 独立复制整套动画。 | `components/animation-workbench/AnimationListPanel.vue` | [motion](../crates/app/src/desktop/motion/mod.rs) |
| AN03 | 循环、末帧保持和恢复 | 已实现 | 对比循环边界及一次性动画结束状态 | `components/animation-workbench/KeyframePropertyPanel.vue` | [motion](../crates/app/src/desktop/motion/mod.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AN04 | 连续和有声段计时 | 已实现 | 静音时冻结语音驱动进度，定位后可恢复 | `types/animation.ts` | [motion](../crates/app/src/desktop/motion/mod.rs) · [timeline](../crates/app/src/engine/timeline.rs) · [tests/timeline](../crates/app/src/tests/timeline.rs) |
| AN05 | 变换轨道 | 已实现 | 位移用相对值，旋转、缩放和镜像按关键帧采样 | `core/AnimationTrackEvaluator.ts` | [tracks](../crates/app/src/desktop/motion/tracks.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AN06 | 透明度轨道 | 已实现 | 验证透明度乘数及出帧 | `core/AnimationTrackEvaluator.ts` | [tracks](../crates/app/src/desktop/motion/tracks.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AN07 | 序列帧轨道 | 已实现 | 按素材、帧率、循环和静止帧播放 | `core/spriteAnimationDriver.ts` | [tracks](../crates/app/src/desktop/motion/tracks.rs) · [timeline](../crates/app/src/engine/timeline.rs) · [render](../crates/app/src/render/mod.rs) |
| AN08 | 特效轨道 | 已实现 | 逐项见FX，支持多层 | `components/animation-workbench/EffectParamsEditor.vue` | [tracks](../crates/app/src/desktop/motion/tracks.rs) · [timeline](../crates/app/src/engine/timeline.rs) · [frame](../crates/app/src/render/frame.rs) |
| AN09 | 轨道复制、删除、调整顺序 | 已实现 | 验证换序和禁用对叠加结果的影响 | `components/animation-workbench/AnimationTimeline.vue` | [motion](../crates/app/src/desktop/motion/mod.rs) · [tests/render](../crates/app/src/tests/render.rs) |
| AN10 | 多轨共用时间尺与播放头 | 已实现 | 多轨共用标尺、播放头与逐帧控制。 | `components/animation-workbench/AnimationTimeline.vue` | [tracks](../crates/app/src/desktop/motion/tracks.rs) · [timeline_panel](../crates/app/src/desktop/timeline_panel.rs) |
| AN11 | 选择预览轨道 | 已实现 | 可选择参与预览的轨道子集。 | `components/animation-workbench/AnimationTimeline.vue` | [workbench](../crates/app/src/desktop/workbench.rs) · [motion](../crates/app/src/desktop/motion/mod.rs) |
| AN12 | 关键帧拖时、插入、复制粘贴与删帧 | 已实现 | 检查时间吸附、同类型粘贴和不覆盖已有帧 | `components/animation-workbench/AnimationTimeline.vue` | [tracks](../crates/app/src/desktop/motion/tracks.rs) · [tests/timeline](../crates/app/src/tests/timeline.rs) |
| AN13 | 关键帧多选与批量删除 | 已实现 | 跨轨多选、批量删除与撤销。 | `components/animation-workbench/AnimationTimeline.vue` | [tracks](../crates/app/src/desktop/motion/tracks.rs) |
| AN14 | 分裂入帧与出帧 | 已实现 | 核对边界采样及中点镜像 | `components/animation-workbench/KeyframePropertyPanel.vue` | [tracks](../crates/app/src/desktop/motion/tracks.rs) · [timeline](../crates/app/src/engine/timeline.rs) · [tests/timeline](../crates/app/src/tests/timeline.rs) |
| AN15 | 缓动选项 | 已实现 | 核对20种选项与采样函数 | `utils/easing.ts` | [inspector](../crates/app/src/desktop/inspector/mod.rs) · [timeline](../crates/app/src/engine/timeline.rs) · [tests/timeline](../crates/app/src/tests/timeline.rs) |
| AN16 | 轨道中心与关键帧补偿 | 已实现 | 修正入帧与出帧位移 | `components/animation-workbench/PivotEditorPanel.vue` | [motion](../crates/app/src/desktop/motion/mod.rs) · [tests/transforms](../crates/app/src/tests/transforms.rs) |
| AN17 | 运动路径 | 已实现 | 切换变换轨道路径与洋葱皮。 | `core/MotionPathOverlay.ts` | [workbench](../crates/app/src/desktop/workbench.rs) · [canvas](../crates/app/src/desktop/canvas.rs) · [tests/timeline](../crates/app/src/tests/timeline.rs) |
| AN18 | 洋葱皮 | 已实现 | 分别调节前后帧数与透明度，导出不含辅助层 | `core/OnionSkinOverlay.ts` | [workbench](../crates/app/src/desktop/workbench.rs) · [tests/timeline](../crates/app/src/tests/timeline.rs) |
| AN19 | 系统走跑预设 | 已实现 | 核对8套、40条轨道、部件及时间 | `presetAnimationCatalog.ts` | [motion](../crates/app/src/desktop/motion/mod.rs) · [tests/timeline](../crates/app/src/tests/timeline.rs) |
| AN20 | 自定义预设保存与套用 | 已实现 | 限定当前角色子树，按别名、名称及回退名绑定 | `utils/presetAnimationMapper.ts` | [motion](../crates/app/src/desktop/motion/mod.rs) · [tests/project](../crates/app/src/tests/project.rs) |
| AN21 | 预设缺失目标手动映射 | 已实现 | 缺失部件手动映射与覆盖确认。 | `components/animation-workbench/AnimationListPanel.vue` | [motion](../crates/app/src/desktop/motion/mod.rs) |
| AN22 | 动画编辑草稿隔离 | 已实现 | 保存退出、放弃或继续编辑，草稿与已保存场景隔离。 | `components/animation-workbench/AnimationWorkbench.vue` | [motion](../crates/app/src/desktop/motion/mod.rs) · [document](../crates/app/src/project/document.rs) |
| AN23 | 画布匹配轨道和回写当前帧 | 已实现 | 已有关键帧可在画布拖动位移、Alt 拖动旋转、Shift 拖动等比缩放、Ctrl/Cmd + Shift 拖动独立轴缩放。 | `components/animation-workbench/AnimationWorkbench.vue` | [canvas](../crates/app/src/desktop/canvas.rs) · [tracks](../crates/app/src/desktop/motion/tracks.rs) |
| AN24 | 关键帧快捷键 | 已实现 | 标尺焦点内的关键帧快捷键。 | `components/animation-workbench/AnimationWorkbench.vue` | [tracks](../crates/app/src/desktop/motion/tracks.rs) · [desktop](../crates/app/src/desktop/mod.rs) |

<a id="fx"></a>

## FX 动态特效，按 DynamicEffectType 逐项核对

| 编号 | 功能 | 状态 | 当前边界或验收目标 | 上游 src | 本地实现、测试或落点 |
| --- | --- | --- | --- | --- | --- |
| FX01 | `wave` | 已实现 | 水平及垂直网格采样轮廓对照，支持双向 | `core/effects/WaveEffect.ts` | [tracks](../crates/app/src/desktop/motion/tracks.rs) · [render/scene.wgsl](../crates/app/src/render/scene.wgsl) · [tests/render](../crates/app/src/tests/render.rs) |
| FX02 | `ribbon` | 已实现 | 验证衰减、相位、双向折叠及透明度 | `core/effects/RibbonEffect.ts` | [tracks](../crates/app/src/desktop/motion/tracks.rs) · [render/scene.wgsl](../crates/app/src/render/scene.wgsl) · [tests/render](../crates/app/src/tests/render.rs) |
| FX03 | `breathe` | 已实现 | 呼吸缩放已覆盖五帧场景对照 | `core/animation/DynamicEffectManager.ts` | [timeline](../crates/app/src/engine/timeline.rs) · [tests/render](../crates/app/src/tests/render.rs) |
| FX04 | `float` | 已实现 | 水平漂移与垂直浮动已覆盖场景对照 | `core/animation/DynamicEffectManager.ts` | [timeline](../crates/app/src/engine/timeline.rs) · [tests/render](../crates/app/src/tests/render.rs) |
| FX05 | `glow` | 已实现 | 固定样本和叠加已校准，半径上限64像素 | `core/GenericAnimationPlayer.ts` | [frame](../crates/app/src/render/frame.rs) · [render/scene.wgsl](../crates/app/src/render/scene.wgsl) · [tests/render](../crates/app/src/tests/render.rs) |
| FX06 | `motion_blur` | 已实现 | 验证速度向量、角度、采样数和正反顺序 | `core/GenericAnimationPlayer.ts` | [frame](../crates/app/src/render/frame.rs) · [render/scene.wgsl](../crates/app/src/render/scene.wgsl) · [tests/render](../crates/app/src/tests/render.rs) |
| FX07 | `jelly` | 已实现 | 核对阻尼、刚度和双轴振荡公式 | `core/animation/DynamicEffectManager.ts` | [tracks](../crates/app/src/desktop/motion/tracks.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| FX08 | `petrify` | 已实现 | 固定种子纹理已比对，跨显卡误差另测 | `core/filters/PetrifyFilter.ts` | [frame](../crates/app/src/render/frame.rs) · [render/scene.wgsl](../crates/app/src/render/scene.wgsl) · [tests/render](../crates/app/src/tests/render.rs) |
| FX09 | `squash` | 已实现 | 核对反向双轴缩放及循环进度重置 | `core/animation/DynamicEffectManager.ts` | [tracks](../crates/app/src/desktop/motion/tracks.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| FX10 | `shake` | 已实现 | 核对水平、垂直和角度范围 | `core/animation/DynamicEffectManager.ts` | [tracks](../crates/app/src/desktop/motion/tracks.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| FX11 | `shatter` | 已实现 | 原版只做二次淡出，可选飞散另计 | `composables/useAnimationWorkbenchRenderer.ts` | [timeline](../crates/app/src/engine/timeline.rs) · [tests/render](../crates/app/src/tests/render.rs) |
| FX12 | 多层滤镜与组透明度 | 已实现 | 测试顺序、嵌套、遮罩及半透明，离屏纹理长边上限4096 | `core/AnimationComposition.ts` | [frame](../crates/app/src/render/frame.rs) · [render/scene.wgsl](../crates/app/src/render/scene.wgsl) · [tests/render](../crates/app/src/tests/render.rs) |

<a id="au"></a>

## AU 配音、音频、字幕与配乐

| 编号 | 功能 | 状态 | 当前边界或验收目标 | 上游 src | 本地实现、测试或落点 |
| --- | --- | --- | --- | --- | --- |
| AU01 | 单段和本场缺失配音批量生成 | 已实现 | 人物与旁白按配置路由到本地或 API；核对单条重配与批量跳过已有配音（QA06）。 | `utils/ttsClient.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [playback](../crates/app/src/desktop/playback.rs) · [media](../crates/app/src/engine/media.rs) |
| AU02 | 本地HTTP协议与音色参数 | 已实现 | 数字音色、语速、音量、Base64、音频 data URL 及失败响应；用解码时长而非服务端估值。 | `utils/ttsClient.ts` | [media](../crates/app/src/engine/media.rs) |
| AU03 | TTS提供者注册与激活 | 已实现 | 模型中心可增删服务实例、选择默认服务并保存；真实供应商验证见 QA05。 | `utils/ttsClient.ts` | [模型中心](../crates/app/src/desktop/models.rs) · [服务配置](ai-api.md) |
| AU04 | 无服务时的手动录音导入 | 已实现 | 读取时长、生成时间文件并可移除 | `components/screenplay/ScreenplayStream.vue` | [script](../crates/app/src/desktop/inspector/script.rs) · [media](../crates/app/src/engine/media.rs) |
| AU05 | 无配音时长估算 | 已实现 | 有有效录音时长则直接采用，否则按字素、语速及标点停顿回退，忽略手动分隔符。 | `utils/ttsClient.ts` | [timeline](../crates/app/src/engine/timeline.rs) |
| AU06 | 语音时间文件与口型同步 | 部分实现 | 裁短片段、句间静息、混排小数点、保存重开已回归。已有停顿分析、逐字 API/JSON 和估算时间；仍需对照中文标注录音校验分句与口型（AI05、QA06）。 | `utils/ttsTiming.ts` | [逐字时间戳](ai-api.md#逐字时间戳) · [时间轴](../crates/app/src/engine/timeline.rs) |
| AU07 | 配音、音效与配乐混音 | 已实现 | 检查同一时间点预览和导出三路声音 | `core/AudioController.ts` | [media](../crates/app/src/engine/media.rs) · [playback](../crates/app/src/desktop/playback.rs) |
| AU08 | 音频暂停续播与重新播放 | 已实现 | 暂停后恢复原位置，重新播放从头开始 | `core/AudioController.ts` | [media](../crates/app/src/engine/media.rs) |
| AU09 | 多轨配乐与场景段落范围 | 已实现 | 可选起止场景和剧本段、音量、循环及淡入淡出 | `components/screenplay/BGMManagerDialog.vue` | [assets](../crates/app/src/desktop/assets.rs) · [media](../crates/app/src/engine/media.rs) |
| AU10 | 字幕显示与清洗 | 已实现 | 自动断句、特殊分隔符清洗、手动片段、逐字高亮、溢出分页与场景 SRT 已接入；覆盖长句与边界回归。 | `utils/slotUtils.ts` | [字幕](../crates/app/src/engine/subtitles.rs) · [编辑](../crates/app/src/desktop/inspector/script.rs) |
| AU11 | 预览前音频准备 | 已实现 | 异步准备及进度，缺失或损坏配音可定位并决定是否继续。 | `components/screenplay/ScriptPreviewDialog.vue` | [playback](../crates/app/src/desktop/playback.rs) · [media](../crates/app/src/engine/media.rs) |

<a id="ex"></a>

## EX 视频导出与工作区

| 编号 | 功能 | 状态 | 当前边界或验收目标 | 上游 src | 本地实现、测试或落点 |
| --- | --- | --- | --- | --- | --- |
| EX01 | 整集MP4带音频导出 | 已实现 | 使用随包或外部 FFmpeg；核对整集 MP4 帧数、混音与总时长。 | `composables/useVideoExport.ts` | [playback](../crates/app/src/desktop/playback.rs) · [media](../crates/app/src/engine/media.rs) |
| EX02 | 导出分辨率、帧率与设置保存 | 已实现 | 可跟随工程或按预设覆盖尺寸与帧率，支持保存与恢复自定义配置、画幅预览及分集队列；待重启和成片复核（QA07）。 | `components/export/ExportConfirmDialog.vue` | [预设与队列](../crates/app/src/desktop/export_tools.rs) · [编码参数](../crates/app/src/engine/encoder.rs) |
| EX03 | 画质档位和硬件编码切换 | 已实现 | 可选画质、编码速度、CPU 或 NVENC/QSV/AMF，自动模式探测并支持 CPU 回退；三家显卡实测见 QA07。 | `components/export/ExportConfirmDialog.vue` | [导出窗口](../crates/app/src/desktop/playback.rs) · [探测](../crates/app/src/engine/encoder.rs) · [导出](../crates/app/src/engine/media.rs) |
| EX04 | 字幕显隐、样式与预览 | 已实现 | 四级样式、七套预设、三种背景、自定义宽度、九宫格与画布拖动已接入，已抽帧核对横竖屏 CPU 导出。 | `components/export/ExportConfirmDialog.vue` | [样式控件](../crates/app/src/desktop/inspector/captions.rs) · [排版](../crates/app/src/engine/subtitles.rs) |
| EX05 | 项目水印开关 | 已实现 | 文字或图片可切换固定与全画面游走，已验实际视频输出；设置见 [视频叠加层](video-overlays.md)。 | `composables/useVideoExport.ts` | [media](../crates/app/src/engine/media.rs) · [video_overlay](../crates/app/src/engine/video_overlay.rs) |
| EX06 | 导出进度与耗时 | 已实现 | 阶段、场次、帧数和耗时；ETA 仅估算帧处理。 | `components/export/ExportProgressDialog.vue` | [media](../crates/app/src/engine/media.rs) · [desktop](../crates/app/src/desktop/mod.rs) |
| EX07 | 取消导出 | 已实现 | 取消当前项并停止队列，回收编码器、清理临时文件，不覆盖目标。 | `components/export/ExportProgressDialog.vue` | [队列](../crates/app/src/desktop/export_tools.rs) · [编码](../crates/app/src/engine/media.rs) |
| EX08 | 导出结果与重试 | 已实现 | 大小、帧数、耗时、效率与未完成项重试。 | `components/export/ExportResultDialog.vue` | [playback](../crates/app/src/desktop/playback.rs) |
| EX09 | 快捷键与焦点保护 | 部分实现 | 切焦、失焦和恢复中心快捷键保护已补。输入焦点、跳帧框、组合键、IME 预编辑与提交帧保护已增强；完整键盘和 IME 人工矩阵待测。 | `composables/useInteraction.ts` | [desktop](../crates/app/src/desktop/mod.rs) · [canvas](../crates/app/src/desktop/canvas.rs) |
| EX10 | 面板缩放、折叠与全屏 | 部分实现 | 缩小时保留停靠栏首选尺寸，浮窗按外框恢复。视图菜单可临时独占舞台并恢复原布局；仍需实机重启与多 DPI 验证。 | `components/SetupEditor.vue` | [布局与测试](../crates/app/src/desktop/workspace.rs) · [播放器](../crates/app/src/desktop/transport.rs) |
| EX11 | 错误提示与恢复 | 部分实现 | 启动线程异常可查看详情并重试；异常页优先展示恢复入口。面板 Result 错误可重开；主编辑流程 panic 后停止写回，恢复中心提供多版本快照、完整性检查、原路径提示与另存副本。连续启动未完成可选只加载内置特效。进程强杀、驱动崩溃只能依靠已落盘快照，不承诺原地恢复 GPU。 | `components/common/ErrorBoundary.vue` | [通知](../crates/app/src/desktop/notices.rs) · [错误页](../crates/app/src/desktop/startup_view.rs) |
| EX12 | 关于页面 | 已实现 | 帮助 → 关于可查看版本、直接引用与参考项目、许可及链接；安装版待复测（QA08）。 | `views/AboutPage.vue` | [关于窗口](../crates/app/src/desktop/menu.rs) |

## AnimationAgent 自有扩展

下表单独维护，不计入上游还原统计。部分实现按当前协作和自动化目标判断。

| 编号 | 能力 | 状态 | 已知边界与验证入口 |
| --- | --- | --- | --- |
| AA01 | .aaproj v1 | 已实现 | ZIP 内分场景 XML 和独立引用表。旧版 .aaproj 按约定不兼容。[封装](../crates/app/src/project/package.rs) · [XML](../crates/app/src/project/xml.rs) |
| AA02 | 外部素材变动提醒 | 已实现 | 相对路径优先，记录大小及 SHA-256，确认后刷新指纹。[存储测试](../crates/app/src/tests/storage.rs) |
| AA03 | .aapack 分享与估算 | 已实现 | 仅打包引用、按内容去重、支持完整包及基于共同工程的差量包。[打包](../crates/app/src/project/share.rs) |
| AA04 | 并发编辑保护 | 已实现 | 校验版本、独立场景合并、同场冲突拒绝覆盖。[提交](../crates/app/src/project/editor.rs) · [测试](../crates/app/src/tests/project.rs) |
| AA05 | 差量三方合并 | 已实现 | 场景整版选择，库条目冲突单独处理。取消、缺失素材、同名音频、时间文件、撤销与重做见[合并测试](../crates/app/src/tests/merge.rs)。[原生冲突框](../tools/merge-dialog-smoke.py)已在 Windows 自动点击并验证取消、混合选择、落盘及撤销。 |
| AA06 | 内置 Agent 与并行派发 | 部分实现 | 已接入 DeepSeek、langchain_rs 消息与提示模板、分场任务和批次写回。已有[工程会话与服务端用量](agent.md#工程会话与用量)，[QA03](qa03-fx01-pk01.md) 已验证批处理断流、重试及场景隔离；[AI12](agent.md#任务中的提问) 已接入主编辑器内提问、回答与取消。多轮真实供应商计量仍未实测。[内置 Agent](../crates/app/src/automation/agent.rs) |
| AA07 | 编辑器 MCP | 部分实现 | 支持场景读写、[Streamable HTTP](../crates/app/src/automation/mcp/http.rs) 与[连接状态](../crates/app/src/desktop/mcp_status.rs)。[源素材工具](../crates/app/src/automation/mcp/source.rs)支持元件导航、受限编辑和另存副本；新增 [apply_track_edits](../crates/app/src/automation/mcp/tracks.rs) 与 [preview_scene](../crates/app/src/automation/mcp/feedback.rs)，布局预览之外可请求[实际合成图、分镜拼图、场景校验、人物及共享轨道编辑](native-extensions.md)。支持普通层关键帧编辑与前后图像比较，只保存新 .anicraft 副本。[工具](../crates/app/src/automation/mcp.rs) |
| AA08 | 外部 Agent 派发 MCP | 已实现 | delegate_scenes 仅向外部调用方开放。此轮未调用付费 API。[服务](../crates/app/src/automation/mcp.rs) |
| AA09 | 可选实体飞散 | 已实现 | aaFragments 默认关闭，开启后支持种子、自旋及重力。上游没有可比的碎片轨迹。[着色器](../crates/app/src/render/scene.wgsl) |
| AA10 | PNG 单帧输出 | 已实现 | 从桌面保存当前帧，验证与预览的相机和时间一致。[菜单](../crates/app/src/desktop/panels.rs) |
| AA11 | 特效插件 API 1（basic / extended / graph） | 已实现 | [接口和示例](effects/README.md)，支持节点分组、64 节点渲染图、嵌套引用与联动更新、跨工程对象匹配与重新绑定、独立插件导出、草稿与单节点实时预览、跨帧反馈异步预热、GPU 与磁盘检查点、独立节点尺寸、图前与图后对象采样、同帧循环检测、多输入无环图、插件 PNG、静态有界循环、1–8 遍滤镜、网格顶点位移与透明度、XML 变换、安装、停用、扫描、参数和依赖核对。保留旧轨道入口。 |
| AA12 | Windows 安装包 | 已实现 | [NSIS 构建与隔离验证](../packaging/windows/README.md)，标准 Release，SP06 两版安装包均已验证双进程、离线重开和卸载保留；关联仅在隔离注册表验证。SP07 尚未重打包。 |
| AA13 | 外部素材导入 | 部分实现 | 支持 Lottie 栅格化、多层预合成图片、蒙版与多动画选择、导入兼容性报告及 PSD 分组、组像素蒙版与拓展混合，[首批格式及验证](imports.md)，新增[有限循环、ZIP 散图序列、图集 JSON、SVG 和视频](native-extensions.md)，支持位图库、位图动画、分层栅格图及 [FLA/XFL 多场景与嵌套补间](imports.md#animate-stage)。已接入[矢量、形状补间、动态遮罩与引导线](imports.md#animate-vector)。[高级形状与纹理](imports.md#animate-advanced)已接入。视频支持[插播、裁剪、变速、分轨与原声混音](ext05-video-assets.md)。复杂工程还原见 IM02b–d，不执行脚本。 |
| AA14 | 独立剧本工作台与工程导入 | 已实现 | [SP01–04](screenplay-workbench.md) 支持独立编辑、聊天、结构化创作、逐场采纳和导入 `.aaproj`。单向交接不代表工程已成功应用。 |
| AA15 | 长篇小说取材与证据 | 已实现 | [SP05-R1](SP05.md#sp05-r1-验收记录) 已验证分章、局部检索、资料卡与分层摘要；真实 DLL 使用本机模拟服务。 |
| AA16 | 章节编排与连载 | 已实现 | [SP07](screenplay-workbench.md#sp07-章节编排与连载) 支持五种模式、分集索引、摘要承接、进度与版本。时长按字数估算；[索引测试](../crates/screenplay/src/index_store/serial_tests.rs)和[工作台测试](../crates/screenplay/src/app/serial_view.rs)不代替跨集生成验收。 |
| AA17 | 本地模型与在线服务 | 已实现 | [模型中心](../crates/app/src/desktop/models.rs) 支持下载、手动导入、校验和默认服务选择；[独立 CPU 推理](local-ai-design.md)已接配音、AI04 人像抠图。目录中的占位功能不计为可用。 |
| AA18 | 录音编排与逐字对齐 | 部分实现 | [AI03 录音追加](../crates/app/src/desktop/models/recording.rs)及撤销已接入；[AI05 时间戳](ai-api.md#逐字时间戳)可导入或估算。已接本地中文 ASR 与 CTC 强制对齐，待真实标注录音复核。 |

## 验证范围与复测

- 从仓库根目录执行 `cargo test --workspace --locked --offline`。这是全量复测命令，不是本轮执行范围。测试数量与清单条数没有一一对应关系。
- 主编辑器定向复测：`cargo test -p animation-agent --lib --release --locked --offline -- ::encoder:: ::subtitles:: playback::tools:: ai:: chat::store:: screenplay notices:: workspace::tests:: api::tests:: --test-threads=1`，47 通过、2 忽略（联网下载、外部 VITS 模型）。不代表三家显卡或付费服务已验收。
- SP07 工作台与核心：`cargo test --release --locked --offline -p screenplay-core -p screenplay`，99 通过、2 忽略。未覆盖付费服务或新版安装包。
- 执行 `cargo test --locked --offline pixel_reference -- --nocapture`。参考输入和误差范围见[校准记录](../crates/app/data/calibration/README.md)。五个时间点来自同一个独立组装的 PixiJS 场景，不能外推到完整播放器或任意显卡。
- [旧结构样例](../examples/legacy-stage.anime) 由本项目生成。上游自带 demo 的场景列表为空。还需非空的真实旧工程，覆盖人物、配音、镜头及多场连续演出。
- [特效与路径](../examples/effects-path.aaproj) 和[组合合成](../examples/group-effects.aaproj) 用于手工回放。检查首帧、中间帧、尾帧、倒拖和重复跳转，保存后重开再对比。
- 审计范围以源码中能识别的用户流程及类型枚举为界。上游 `types/screenplay.ts` 的 21 个 ActionType 对应 AC01–AC21，`types/animation.ts` 的 4 种轨道对应 AN05–AN08，11 个 DynamicEffectType 对应 FX01–FX11。FX12 单列多层合成。新增枚举值时补行，不复用已发出的编号。
