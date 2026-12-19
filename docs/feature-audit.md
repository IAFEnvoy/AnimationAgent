# AnimationAgent 功能还原清单

本次按 FunnyAnimationAssitant Community Edition 的用户操作、文件格式和运行时行为核对。优先处理会改变旧工程画面、时间或数据的差异，然后补齐手动制作流程。**先看下表定位模块，再按固定编号追踪缺口。**

| 模块 | 已实现 | 部分实现 | 未实现 | 合计 |
| --- | ---: | ---: | ---: | ---: |
| [PR 工程、分集和场景](#pr) | 6 | 5 | 3 | 14 |
| [AS 素材库、元件和模板](#as) | 4 | 6 | 9 | 19 |
| [CH 人物、表情与演员](#ch) | 4 | 5 | 5 | 14 |
| [SC 布景、拾取与层级](#sc) | 9 | 4 | 4 | 17 |
| [TX 文字、灯光、画面特效与遮罩](#tx) | 5 | 7 | 4 | 16 |
| [SB 剧本流、槽位和动作编排](#sb) | 4 | 6 | 6 | 16 |
| [AC 剧本动作，按 ActionType 逐项核对](#ac) | 8 | 13 | 0 | 21 |
| [AN 动画工作台、关键帧与动作库](#an) | 15 | 5 | 4 | 24 |
| [FX 动态特效，按 DynamicEffectType 逐项核对](#fx) | 12 | 0 | 0 | 12 |
| [AU 配音、音频、字幕与配乐](#au) | 5 | 5 | 1 | 11 |
| [EX 视频导出与工作区](#ex) | 1 | 6 | 5 | 12 |
| **合计** | 73 | 62 | 41 | 176 |

### 如何读表

- **已实现**表示在本行范围内能找到可用的入口和处理逻辑。纯运行时功能按执行路径判断。未经逐像素验证的项目不承诺视觉一致。
- **部分实现**表示已有可用子集，仍缺参数、编辑步骤或明确的行为对照。只读已有字段不代表能手动创建同样的动作。
- **未实现**表示在当前源码中未找到相应的可操作路径。此时最后一列链接的是相邻模块或建议落点。
- 行数表示核对项数量。一个预设按钮和一套录制流程的工作量不同，不能直接换算成整体还原率。扩展功能另列，未把上游标注待开发的占位页、云端账号或付费服务纳入。
- 本次为源码静态审计和现有测试复跑。末列中的测试文件只覆盖相关行为，**验收栏是复测目标**，不代表每项都已人工操作。上游可见入口、类型声明与实际渲染行为有差异时，优先记录运行时行为。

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
| PR03 | 空闲自动保存与退出保护 | 已实现 | 空闲约450毫秒写盘，写入失败时阻止关闭 | `composables/useAutoSave.ts` | [desktop](../crates/app/src/desktop/mod.rs) |
| PR04 | 工程目录入口与文件选择 | 部分实现 | 可选文件或拖入，缺目录发现和多工程选择 | `views/ProjectHomePage.vue` | [desktop](../crates/app/src/desktop/mod.rs) |
| PR05 | 工程内文件树与缩略图浏览 | 未实现 | 补目录展开、媒体筛选和缩略图 | `components/FileBrowserDialog.vue` | [desktop](../crates/app/src/desktop/mod.rs) |
| PR06 | 分集管理 | 部分实现 | 可新增、切换和改名，补删除分集及确认流程 | `views/ProjectHomePage.vue` | [panels](../crates/app/src/desktop/panels.rs) |
| PR07 | 空白场景、改名、排序与删除 | 已实现 | 重开后核对顺序及删除结果 | `components/screenplay/SceneContainerHeader.vue` | [panels](../crates/app/src/desktop/panels.rs) · [document](../crates/app/src/project/document.rs) |
| PR08 | 复制场景 | 部分实现 | 当前复制含剧本的整场，补仅复制初始布景 | `components/screenplay/SceneCreationDialog.vue` | [document](../crates/app/src/project/document.rs) |
| PR09 | 续接上场结束状态 | 未实现 | 生成终态快照，剔除已退场对象并清空后续动作 | `components/screenplay/SceneCreationDialog.vue` | [document](../crates/app/src/project/document.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| PR10 | 撤销、重做 | 已实现 | 验证撤销本地改动时保留其他场景的远端提交 | `composables/useUndoRedo.ts` | [document](../crates/app/src/project/document.rs) · [panels](../crates/app/src/desktop/panels.rs) |
| PR11 | .anime读写与旧screenplays同步 | 已实现 | 同集双表优先旧表，导入后另存，不改源文件 | `types/project.ts` | [editor](../crates/app/src/project/editor.rs) · [document](../crates/app/src/project/document.rs) · [tests/project](../crates/app/src/tests/project.rs) |
| PR12 | v1左上角坐标转中心坐标 | 未实现 | 核对旧道具、背景与动作坐标迁移，不等同于读取旧screenplays | `utils/coordinateMigration.ts` | [editor](../crates/app/src/project/editor.rs) · [document](../crates/app/src/project/document.rs) |
| PR13 | 跨目录素材与扩展字段 | 部分实现 | 重定位已做，验证上游忽略剪切、静音和飞散扩展后的结果 | `utils/fileSystem.ts` | [document](../crates/app/src/project/document.rs) · [package](../crates/app/src/project/package.rs) · [tests/storage](../crates/app/src/tests/storage.rs) |
| PR14 | 分集卡片与工程概览 | 部分实现 | 能查看分集列表和名称，补数量摘要和卡片入口 | `components/ProjectInfoCard.vue` | [panels](../crates/app/src/desktop/panels.rs) |

<a id="as"></a>

## AS 素材库、元件和模板

| 编号 | 功能 | 状态 | 当前边界或验收目标 | 上游 src | 本地实现、测试或落点 |
| --- | --- | --- | --- | --- | --- |
| AS01 | 道具、背景、表情、音效多文件导入 | 已实现 | 按类别导入图片和音频并放入场景 | `views/AssetManagerPage.vue` | [assets](../crates/app/src/desktop/assets.rs) · [document](../crates/app/src/project/document.rs) |
| AS02 | 名称和已有标签搜索 | 已实现 | 输入标签和部分名称可定位素材 | `components/AssetBrowser.vue` | [assets](../crates/app/src/desktop/assets.rs) |
| AS03 | 标签编辑与已有标签推荐 | 未实现 | 补添加、删除、去重和复用标签 | `components/common/TagSelectDialog.vue` | [assets](../crates/app/src/desktop/assets.rs) · [library](../crates/app/src/desktop/library.rs) |
| AS04 | 分类筛选和创建时间排序 | 未实现 | 补静态、动态、性别及新旧排序 | `components/BackgroundManager.vue` | [assets](../crates/app/src/desktop/assets.rs) |
| AS05 | 目录批量识别与预览 | 未实现 | 单图生成静态项，子目录按文件名排序生成序列 | `components/AssetImportDialog.vue` | [assets](../crates/app/src/desktop/assets.rs) · [document](../crates/app/src/project/document.rs) |
| AS06 | 表情专用目录导入 | 未实现 | 批量设置性别、混合及默认帧并预览 | `components/ExpressionImportDialog.vue` | [assets](../crates/app/src/desktop/assets.rs) · [library](../crates/app/src/desktop/library.rs) |
| AS07 | 音效目录批量配置 | 未实现 | 补导入前列表和统一标签 | `components/SoundImportDialog.vue` | [assets](../crates/app/src/desktop/assets.rs) |
| AS08 | 素材卡片缩略图缓存 | 未实现 | 生成、持久化并在替换后失效 | `utils/ThumbnailManager.ts` | [assets](../crates/app/src/desktop/assets.rs) |
| AS09 | 素材删除与批量管理 | 部分实现 | 单项删除有引用检查，补全选、反选和批量反馈 | `components/PropManager.vue` | [assets](../crates/app/src/desktop/assets.rs) · [library](../crates/app/src/desktop/library.rs) |
| AS10 | 背景静态图与序列帧 | 部分实现 | 可编辑帧和循环，补独立静止图及按住预览 | `components/BackgroundEditorModal.vue` | [library](../crates/app/src/desktop/library.rs) · [render](../crates/app/src/render/mod.rs) |
| AS11 | 道具静态图与序列帧 | 部分实现 | 核对独立封面、默认帧与播放测试 | `components/PropEditorModal.vue` | [library](../crates/app/src/desktop/library.rs) · [render](../crates/app/src/render/mod.rs) |
| AS12 | 音效元数据及试听 | 部分实现 | 导入和场景播放可用，补素材级试听及编辑 | `components/SoundEditorModal.vue` | [assets](../crates/app/src/desktop/assets.rs) · [library](../crates/app/src/desktop/library.rs) |
| AS13 | 元件多素材与当前素材 | 已实现 | 添加图片、序列并切换当前素材 | `components/SymbolMaterialManagerDialog.vue` | [library](../crates/app/src/desktop/library.rs) · [object](../crates/app/src/desktop/inspector/object.rs) · [render](../crates/app/src/render/mod.rs) |
| AS14 | 元件批量编辑与预览 | 部分实现 | 补批量删除、按住测试及自定义静止图 | `components/SymbolMaterialManagerDialog.vue` | [library](../crates/app/src/desktop/library.rs) |
| AS15 | 场景存为模板并实例化 | 已实现 | 再次插入后内部ID及引用指向新副本 | `utils/sceneTemplateEngine.ts` | [assets](../crates/app/src/desktop/assets.rs) · [document](../crates/app/src/project/document.rs) |
| AS16 | 场景模板独立管理 | 部分实现 | 可保存、插入和移除，补独立编辑、标签与缩略图 | `components/SceneTemplateEditor.vue` | [assets](../crates/app/src/desktop/assets.rs) · [document](../crates/app/src/project/document.rs) |
| AS17 | 实例化前模板预览 | 未实现 | 预览后取消不改场景 | `components/SceneTemplatePreviewDialog.vue` | [assets](../crates/app/src/desktop/assets.rs) |
| AS18 | 选择部分对象存为模板 | 未实现 | 补勾选子集、父子联动及仅导出选中对象依赖 | `components/SaveTemplateDialog.vue` | [assets](../crates/app/src/desktop/assets.rs) |
| AS19 | 按时长自动分类音频 | 未实现 | 超过20秒默认配乐，允许手动覆盖分类 | `components/SoundImportDialog.vue` | [assets](../crates/app/src/desktop/assets.rs) |

<a id="ch"></a>

## CH 人物、表情与演员

| 编号 | 功能 | 状态 | 当前边界或验收目标 | 上游 src | 本地实现、测试或落点 |
| --- | --- | --- | --- | --- | --- |
| CH01 | 组合转人物与再次实例化 | 已实现 | 验证子层、渲染链与动画目标重映射 | `components/CompositeCharacterEditor.vue` | [library](../crates/app/src/desktop/library.rs) · [document](../crates/app/src/project/document.rs) · [tests/project](../crates/app/src/tests/project.rs) |
| CH02 | 人物独立编辑与预览 | 部分实现 | 使用场景组装，补独立草稿、性别、预览和封面 | `components/CompositeCharacterEditor.vue` | [library](../crates/app/src/desktop/library.rs) · [assets](../crates/app/src/desktop/assets.rs) |
| CH03 | 外部人物配置导入 | 未实现 | 解析上游config.json配置、关联资源并报告缺项 | `utils/configImporter.ts` | [library](../crates/app/src/desktop/library.rs) · [document](../crates/app/src/project/document.rs) |
| CH04 | 跨人物复制结构和动画 | 未实现 | 补来源选择、部件映射预览及确认 | `components/CompositeCharacterEditor.vue` | [library](../crates/app/src/desktop/library.rs) |
| CH05 | 跨人物复制时的匹配与跳过报告 | 未实现 | 对照名称匹配结果显示未匹配部件、跳过轨道和覆盖范围 | `components/character-editor/dialogs/CharacterSyncPreviewDialog.vue` | [library](../crates/app/src/desktop/library.rs) · [document](../crates/app/src/project/document.rs) |
| CH06 | 部件命名诊断 | 部分实现 | 绑定时报缺失和歧义，补推荐名覆盖、定位和一键修正 | `components/character-editor/NamingCheckPanel.vue` | [motion](../crates/app/src/desktop/motion/mod.rs) |
| CH07 | 表情默认帧、说话帧及帧率 | 已实现 | 静止和有声区间切换对应帧 | `components/ExpressionEditorModal.vue` | [library](../crates/app/src/desktop/library.rs) · [render](../crates/app/src/render/mod.rs) |
| CH08 | 表情锚点、镜像与缩放 | 部分实现 | 参数可编辑，补拖动校准、居中重置及原尺寸对齐 | `components/ExpressionAnchorCanvas.vue` | [library](../crates/app/src/desktop/library.rs) · [frame](../crates/app/src/render/frame.rs) |
| CH09 | 按住模拟说话 | 未实现 | 不进入场景即可测试并在松开后恢复 | `components/ExpressionPreview.vue` | [library](../crates/app/src/desktop/library.rs) |
| CH10 | 演员创建、名称、别名与音色 | 部分实现 | 已能创建和配置，补删除演员及已引用台词提示 | `components/screenplay/ActorConfigDialog.vue` | [library](../crates/app/src/desktop/library.rs) |
| CH11 | 演员入场与对白选角 | 已实现 | 选择场景中的说话对象并绑定台词 | `components/screenplay/InstanceSelectorDialog.vue` | [library](../crates/app/src/desktop/library.rs) · [script](../crates/app/src/desktop/inspector/script.rs) |
| CH12 | 表情选择与状态切换 | 部分实现 | 可指定表情，补缩略图筛选及跨实例状态验证 | `components/screenplay/ExpressionSelectorDialog.vue` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| CH13 | 旁白音色和语速 | 已实现 | 单独配置后用于旁白合成 | `components/screenplay/NarratorConfigDialog.vue` | [library](../crates/app/src/desktop/library.rs) · [media](../crates/app/src/engine/media.rs) |
| CH14 | 音色检索、性别过滤与试听 | 未实现 | 补候选列表、筛选和试听，保留手输音色ID | `components/screenplay/VoiceSelectorPanel.vue` | [library](../crates/app/src/desktop/library.rs) |

<a id="sc"></a>

## SC 布景、拾取与层级

| 编号 | 功能 | 状态 | 当前边界或验收目标 | 上游 src | 本地实现、测试或落点 |
| --- | --- | --- | --- | --- | --- |
| SC01 | 图层选中、显隐和层级值 | 已实现 | 画布和图层列表双向选择并更新绘制顺序 | `components/SceneObjectList.vue` | [panels](../crates/app/src/desktop/panels.rs) · [object](../crates/app/src/desktop/inspector/object.rs) |
| SC02 | 复制组合与删除引用 | 已实现 | 复制嵌套组后编辑副本不改变原组 | `components/SceneObjectList.vue` | [document](../crates/app/src/project/document.rs) · [tests/transforms](../crates/app/src/tests/transforms.rs) |
| SC03 | 画布缩放、适配与平移 | 已实现 | 滚轮和按钮缩放，中键平移并复位 | `components/ZoomControls.vue` | [canvas](../crates/app/src/desktop/canvas.rs) |
| SC04 | 对象拾取 | 部分实现 | 目前按变换后的几何范围拾取，核对透明区域和遮罩穿透 | `composables/useScenePicking.ts` | [canvas](../crates/app/src/desktop/canvas.rs) |
| SC05 | 穿透管理 | 未实现 | 补加入穿透、隐藏、列表选中和恢复拾取 | `components/PassThroughPanel.vue` | [canvas](../crates/app/src/desktop/canvas.rs) |
| SC06 | 组合锁定与深入选择 | 未实现 | 区分选中组合和直接选中子层，锁定仅作编辑状态 | `types/sceneObject.ts` | [canvas](../crates/app/src/desktop/canvas.rs) · [panels](../crates/app/src/desktop/panels.rs) |
| SC07 | 拖动、角点缩放、旋转及微调 | 已实现 | 核对父级旋转缩放后的方向键位移和角度吸附 | `core/SimpleGizmo.ts` | [canvas](../crates/app/src/desktop/canvas.rs) · [desktop](../crates/app/src/desktop/mod.rs) |
| SC08 | 改轴保持姿态 | 已实现 | 布景及分裂关键帧换轴前后世界坐标一致 | `core/TransformPivotCompensation.ts` | [canvas](../crates/app/src/desktop/canvas.rs) · [motion](../crates/app/src/desktop/motion/mod.rs) · [tests/transforms](../crates/app/src/tests/transforms.rs) |
| SC09 | 多选、对齐与平均分布 | 已实现 | 支持同父级组合，拒绝父子混选造成的重复移动 | `components/SetupEditor.vue` | [workbench](../crates/app/src/desktop/workbench.rs) · [panels](../crates/app/src/desktop/panels.rs) · [tests/transforms](../crates/app/src/tests/transforms.rs) |
| SC10 | 组合、解组与换父级 | 已实现 | 保留布景世界矩阵，拒绝环和奇异父级 | `utils/compositeTransform.ts` | [document](../crates/app/src/project/document.rs) · [tests/transforms](../crates/app/src/tests/transforms.rs) |
| SC11 | 成组模式与批量管理 | 部分实现 | 可勾选后成组，补独立模式下的成员调整与取消 | `components/GroupingModePanel.vue` | [panels](../crates/app/src/desktop/panels.rs) · [document](../crates/app/src/project/document.rs) |
| SC12 | 实体组合与联合组合 | 已实现 | 分别核对整组离屏和成员跨层绘制 | `core/CompositeRenderTarget.ts` | [frame](../crates/app/src/render/frame.rs) · [timeline](../crates/app/src/engine/timeline.rs) · [tests/render](../crates/app/src/tests/render.rs) |
| SC13 | 自定义渲染链 | 部分实现 | 能读链及改组时维护顺序，补显式重排和异常链修复 | `utils/renderChainManager.ts` | [timeline](../crates/app/src/engine/timeline.rs) · [document](../crates/app/src/project/document.rs) |
| SC14 | 真实渲染顺序检查 | 未实现 | 按组展示实际绘制顺序和层级 | `components/SceneRenderChainDialog.vue` | [panels](../crates/app/src/desktop/panels.rs) |
| SC15 | 实例别名 | 已实现 | 支持别名编辑及动作寻址 | `components/InstanceAliasDialog.vue` | [motion](../crates/app/src/desktop/motion/mod.rs) |
| SC16 | 摄像机初始构图 | 部分实现 | 可设置中心和变焦，核对可视化取景与边界 | `components/CameraInspector.vue` | [object](../crates/app/src/desktop/inspector/object.rs) · [transform](../crates/app/src/render/transform.rs) |
| SC17 | 图层被遮罩提示 | 未实现 | 列表标出裁切关系并定位遮罩 | `components/SceneObjectList.vue` | [panels](../crates/app/src/desktop/panels.rs) |

<a id="tx"></a>

## TX 文字、灯光、画面特效与遮罩

| 编号 | 功能 | 状态 | 当前边界或验收目标 | 上游 src | 本地实现、测试或落点 |
| --- | --- | --- | --- | --- | --- |
| TX01 | 文本、字体、粗斜体与对齐 | 已实现 | 验证系统字体、字号、字形及对齐 | `components/ObjectPropertiesPanel.vue` | [object](../crates/app/src/desktop/inspector/object.rs) · [typography](../crates/app/src/render/typography.rs) |
| TX02 | 换行、竖排、字距与行高 | 部分实现 | 补中英文混排和超长文本对照 | `utils/textUtils.ts` | [typography](../crates/app/src/render/typography.rs) · [object](../crates/app/src/desktop/inspector/object.rs) |
| TX03 | 渐变文字和圆角底色 | 已实现 | 多色标和角度，底色含内边距、圆角与透明度 | `components/ObjectPropertiesPanel.vue` | [typography](../crates/app/src/render/typography.rs) · [frame](../crates/app/src/render/frame.rs) |
| TX04 | 描边与投影 | 部分实现 | 有描边和偏移投影，补阴影模糊及边缘对照 | `components/ObjectPropertiesPanel.vue` | [typography](../crates/app/src/render/typography.rs) · [object](../crates/app/src/desktop/inspector/object.rs) |
| TX05 | 常用字号预设 | 未实现 | 有连续数值输入，补标准字号快捷列表 | `utils/textStylePresets.ts` | [object](../crates/app/src/desktop/inspector/object.rs) |
| TX06 | 打字机显现 | 部分实现 | 依速度截取文本，核对复杂字符、重播及停止 | `core/TextRevealController.ts` | [render](../crates/app/src/render/mod.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| TX07 | 环境、点光与锥形光 | 已实现 | 验证受光开关、光色、半径、锥角和边缘 | `core/filters/LightingFilter.ts` | [frame](../crates/app/src/render/frame.rs) · [render/scene.wgsl](../crates/app/src/render/scene.wgsl) · [object](../crates/app/src/desktop/inspector/object.rs) |
| TX08 | 光源闪烁及多光合成 | 部分实现 | 当前最多8个局部光源，补衰减、闪烁和免光层对照 | `utils/lightRuntime.ts` | [frame](../crates/app/src/render/frame.rs) · [render/scene.wgsl](../crates/app/src/render/scene.wgsl) |
| TX09 | 灯光预设库 | 未实现 | 补创建时选择、属性中一键应用 | `utils/lightPresets.ts` | [object](../crates/app/src/desktop/inspector/object.rs) |
| TX10 | 黑幕、眼睛开合和中心孔洞 | 部分实现 | 可手配开合与形状，补三种命名预设和预览 | `components/ScreenEffectPickerDialog.vue` | [object](../crates/app/src/desktop/inspector/object.rs) · [frame](../crates/app/src/render/frame.rs) |
| TX11 | 圆、横椭圆、纵椭圆、矩形与羽化 | 部分实现 | 支持形状，羽化按比例近似，补像素半径及极值验证 | `utils/screenEffectRenderer.ts` | [frame](../crates/app/src/render/frame.rs) · [render/scene.wgsl](../crates/app/src/render/scene.wgsl) |
| TX12 | 画面特效绑定目标与偏移 | 未实现 | 补targetId和offsetX/Y随目标世界坐标变化 | `types/sceneObject.ts` | [frame](../crates/app/src/render/frame.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| TX13 | 画面光斑混合与衰减 | 未实现 | 补ADD、SCREEN及线性、二次、平滑衰减 | `utils/screenEffectRenderer.ts` | [render/scene.wgsl](../crates/app/src/render/scene.wgsl) · [frame](../crates/app/src/render/frame.rs) |
| TX14 | 矩形与椭圆遮罩 | 已实现 | 编辑尺寸和目标，验证移动、叠加交集与回跳 | `core/maskRenderer.ts` | [object](../crates/app/src/desktop/inspector/object.rs) · [frame](../crates/app/src/render/frame.rs) · [tests/render](../crates/app/src/tests/render.rs) |
| TX15 | 遮罩目标管理 | 部分实现 | 支持勾选，补不合法目标和层级变化时的约束 | `components/animation-workbench/MaskTargetsSection.vue` | [object](../crates/app/src/desktop/inspector/object.rs) · [script](../crates/app/src/desktop/inspector/script.rs) |
| TX16 | 普通混合与正片叠底 | 已实现 | 核对半透明前景与彩色背景的混色 | `components/ExpressionEditorModal.vue` | [render](../crates/app/src/render/mod.rs) · [render/scene.wgsl](../crates/app/src/render/scene.wgsl) · [tests/render](../crates/app/src/tests/render.rs) |

<a id="sb"></a>

## SB 剧本流、槽位和动作编排

| 编号 | 功能 | 状态 | 当前边界或验收目标 | 上游 src | 本地实现、测试或落点 |
| --- | --- | --- | --- | --- | --- |
| SB01 | 对白、旁白与演出段 | 已实现 | 增删、上移下移、台词及演出时长编辑 | `components/screenplay/ScreenplayStream.vue` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline_panel](../crates/app/src/desktop/timeline_panel.rs) |
| SB02 | 跨场景剧本流 | 部分实现 | 逐场编辑可用，补整集连续滚动、折叠和段数显示 | `components/screenplay/SceneContainerHeader.vue` | [panels](../crates/app/src/desktop/panels.rs) · [timeline_panel](../crates/app/src/desktop/timeline_panel.rs) |
| SB03 | 分句、字幕和前后留白槽 | 部分实现 | 已按标点、字符权重和留白拆分，补强弱断句、长度阈值和边界用例 | `utils/slotUtils.ts` | [timeline](../crates/app/src/engine/timeline.rs) |
| SB04 | 起始槽、跨度和缓动 | 已实现 | 验证跨槽持续动作起止及进度 | `components/ActionInspector.vue` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| SB05 | 同槽执行顺序 | 部分实现 | 已读取order，补兼容排序、提前、延后与恢复默认 | `utils/actionOrder.ts` | [timeline](../crates/app/src/engine/timeline.rs) · [script](../crates/app/src/desktop/inspector/script.rs) |
| SB06 | 动作时间条与参考台词 | 部分实现 | 可编辑槽位数值，补拖动条、拉伸端点和出生动作约束 | `components/ActionSequencer.vue` | [timeline_panel](../crates/app/src/desktop/timeline_panel.rs) · [script](../crates/app/src/desktop/inspector/script.rs) |
| SB07 | 按对象筛选与组合折叠 | 未实现 | 补活跃、选中、自定义筛选和批量清除 | `components/ActionSequencer.vue` | [timeline_panel](../crates/app/src/desktop/timeline_panel.rs) |
| SB08 | 编排预览对话框 | 部分实现 | 已有主画布播放，补编排时直接预览草稿及关闭后还原 | `components/ActionPreviewDialog.vue` | [playback](../crates/app/src/desktop/playback.rs) · [timeline_panel](../crates/app/src/desktop/timeline_panel.rs) |
| SB09 | 布景与演出模式切换 | 已实现 | 验证回到布景不会把播放姿态写入初值 | `components/SceneEditMode.vue` | [timeline_panel](../crates/app/src/desktop/timeline_panel.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| SB10 | 单场预览与整集连续预览 | 部分实现 | 已能跨场播放，补仅播本场并在场末停止 | `components/screenplay/ScenePreviewDialog.vue` | [playback](../crates/app/src/desktop/playback.rs) · [timeline_panel](../crates/app/src/desktop/timeline_panel.rs) |
| SB11 | 播放、暂停、回到开头与定位 | 已实现 | 跳转后核对画面及声音起点 | `components/screenplay/ScenePlayer.vue` | [playback](../crates/app/src/desktop/playback.rs) · [timeline_panel](../crates/app/src/desktop/timeline_panel.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| SB12 | 画布操作录制成剧本动作 | 未实现 | 拖动、旋转、缩放按布局或动画模式写入当前槽，初始布景保持不变 | `components/ActionEditor.vue` | [canvas](../crates/app/src/desktop/canvas.rs) · [script](../crates/app/src/desktop/inspector/script.rs) |
| SB13 | 相机切镜与运镜录制 | 未实现 | 取景变化自动写入对应瞬时或持续动作 | `components/ActionEditor.vue` | [canvas](../crates/app/src/desktop/canvas.rs) · [script](../crates/app/src/desktop/inspector/script.rs) |
| SB14 | 属性差异录制 | 未实现 | 灯光、转场和文字仅记录变化字段，重复调整更新已有动作 | `components/ActionEditor.vue` | [object](../crates/app/src/desktop/inspector/object.rs) · [script](../crates/app/src/desktop/inspector/script.rs) |
| SB15 | 同槽镜头冲突约束 | 未实现 | 复现互斥动作禁用条件，保留合法组合 | `utils/cameraActionRules.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| SB16 | 单个剧本段隔离播放 | 未实现 | 仅播放指定段，带入之前的状态并在段末停下 | `components/screenplay/ScenePlayer.vue` | [playback](../crates/app/src/desktop/playback.rs) |

<a id="ac"></a>

## AC 剧本动作，按 ActionType 逐项核对

| 编号 | 功能 | 状态 | 当前边界或验收目标 | 上游 src | 本地实现、测试或落点 |
| --- | --- | --- | --- | --- | --- |
| AC01 | `set_scene_structure` | 部分实现 | 新建默认为换父级，可读成组和解组，补完整操作构造及历史动作姿态验证 | `utils/setSceneStructureAction.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC02 | `set_transform` | 已实现 | 设置位移、旋转、缩放、透明度后立即生效 | `components/ActionInspector.vue` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC03 | `set_visual` | 部分实现 | 面板仅显隐，补镜像与层级 | `components/ActionInspector.vue` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC04 | `set_lifecycle` | 已实现 | 检查出生、消失和段末自动退场 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC05 | `set_composite` | 部分实现 | 可切换组合模式，补自定义成员绘制顺序 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC06 | `set_mask` | 已实现 | 可换形状、尺寸和目标列表 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC07 | `set_anim` | 部分实现 | 同槽多动画、语音时机及段末停止可用，补循环覆盖和同名冲突对照 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC08 | `set_audio` | 部分实现 | 播停暂停继续可用，补动作级音量、循环和淡入淡出 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [media](../crates/app/src/engine/media.rs) |
| AC09 | `set_screen_effect` | 部分实现 | 仅开放开合，补颜色、孔洞、绑定和光斑参数 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC10 | `set_light` | 部分实现 | 仅开放强度，补颜色、半径、方向和闪烁 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC11 | `set_material` | 已实现 | 从元件列表选择并切换当前素材 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC12 | `set_text` | 部分实现 | 面板只改内容，补字体、排版及样式参数 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC13 | `set_text_reveal` | 已实现 | 验证开始显现和立即显示全文 | `core/TextRevealController.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) · [render](../crates/app/src/render/mod.rs) |
| AC14 | `camera_cut` | 已实现 | 验证切镜时机、中心及变焦 | `components/CameraInspector.vue` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC15 | `tween_transform` | 已实现 | 起点终点、跨槽插值与缓动可调 | `components/ActionInspector.vue` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC16 | `tween_screen_effect` | 部分实现 | 补开合以外的尺寸、位置、颜色和羽化插值 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC17 | `tween_light` | 部分实现 | 补强度以外的颜色、半径及角度插值 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC18 | `tween_text` | 部分实现 | 字色和字号可调，补字距和描边宽度 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC19 | `camera_move` | 已实现 | 跨槽调整中心和缩放，核对首尾位置 | `components/CameraInspector.vue` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC20 | `camera_shake` | 部分实现 | 已执行衰减，面板缺decay开关 | `types/screenplay.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AC21 | `camera_follow` | 部分实现 | 可选目标，补别名、偏移编辑和嵌套目标世界坐标 | `utils/cameraActionRules.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [timeline](../crates/app/src/engine/timeline.rs) |

<a id="an"></a>

## AN 动画工作台、关键帧与动作库

| 编号 | 功能 | 状态 | 当前边界或验收目标 | 上游 src | 本地实现、测试或落点 |
| --- | --- | --- | --- | --- | --- |
| AN01 | 新建、命名、删除与初始播放 | 已实现 | 保存后重开，验证进场触发 | `components/animation-workbench/AnimationListPanel.vue` | [motion](../crates/app/src/desktop/motion/mod.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AN02 | 复制整套动画 | 未实现 | 独立复制所有轨道，重命名后可单独修改 | `components/animation-workbench/AnimationListPanel.vue` | [motion](../crates/app/src/desktop/motion/mod.rs) |
| AN03 | 循环、末帧保持和恢复 | 已实现 | 对比循环边界及一次性动画结束状态 | `components/animation-workbench/KeyframePropertyPanel.vue` | [motion](../crates/app/src/desktop/motion/mod.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AN04 | 连续和有声段计时 | 已实现 | 静音时冻结语音驱动进度，定位后可恢复 | `types/animation.ts` | [motion](../crates/app/src/desktop/motion/mod.rs) · [timeline](../crates/app/src/engine/timeline.rs) · [tests/timeline](../crates/app/src/tests/timeline.rs) |
| AN05 | 变换轨道 | 已实现 | 位移用相对值，旋转、缩放和镜像按关键帧采样 | `core/AnimationTrackEvaluator.ts` | [tracks](../crates/app/src/desktop/motion/tracks.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AN06 | 透明度轨道 | 已实现 | 验证透明度乘数及出帧 | `core/AnimationTrackEvaluator.ts` | [tracks](../crates/app/src/desktop/motion/tracks.rs) · [timeline](../crates/app/src/engine/timeline.rs) |
| AN07 | 序列帧轨道 | 已实现 | 按素材、帧率、循环和静止帧播放 | `core/spriteAnimationDriver.ts` | [tracks](../crates/app/src/desktop/motion/tracks.rs) · [timeline](../crates/app/src/engine/timeline.rs) · [render](../crates/app/src/render/mod.rs) |
| AN08 | 特效轨道 | 已实现 | 逐项见FX，支持多层 | `components/animation-workbench/EffectParamsEditor.vue` | [tracks](../crates/app/src/desktop/motion/tracks.rs) · [timeline](../crates/app/src/engine/timeline.rs) · [frame](../crates/app/src/render/frame.rs) |
| AN09 | 轨道复制、删除、调整顺序 | 已实现 | 验证换序和禁用对叠加结果的影响 | `components/animation-workbench/AnimationTimeline.vue` | [motion](../crates/app/src/desktop/motion/mod.rs) · [tests/render](../crates/app/src/tests/render.rs) |
| AN10 | 多轨共用时间尺与播放头 | 部分实现 | 有单轨游标和剧本时间轴，补同屏多轨、播放头和逐帧控制 | `components/animation-workbench/AnimationTimeline.vue` | [tracks](../crates/app/src/desktop/motion/tracks.rs) · [timeline_panel](../crates/app/src/desktop/timeline_panel.rs) |
| AN11 | 选择预览轨道 | 部分实现 | 有路径单轨和全场预览，补任意轨道子集预览 | `components/animation-workbench/AnimationTimeline.vue` | [workbench](../crates/app/src/desktop/workbench.rs) · [motion](../crates/app/src/desktop/motion/mod.rs) |
| AN12 | 关键帧拖时、插入、复制粘贴与删帧 | 已实现 | 检查时间吸附、同类型粘贴和不覆盖已有帧 | `components/animation-workbench/AnimationTimeline.vue` | [tracks](../crates/app/src/desktop/motion/tracks.rs) · [tests/timeline](../crates/app/src/tests/timeline.rs) |
| AN13 | 关键帧多选与批量删除 | 未实现 | 补多选、统一删除和撤销 | `components/animation-workbench/AnimationTimeline.vue` | [tracks](../crates/app/src/desktop/motion/tracks.rs) |
| AN14 | 分裂入帧与出帧 | 已实现 | 核对边界采样及中点镜像 | `components/animation-workbench/KeyframePropertyPanel.vue` | [tracks](../crates/app/src/desktop/motion/tracks.rs) · [timeline](../crates/app/src/engine/timeline.rs) · [tests/timeline](../crates/app/src/tests/timeline.rs) |
| AN15 | 缓动选项 | 已实现 | 核对20种选项与采样函数 | `utils/easing.ts` | [inspector](../crates/app/src/desktop/inspector/mod.rs) · [timeline](../crates/app/src/engine/timeline.rs) · [tests/timeline](../crates/app/src/tests/timeline.rs) |
| AN16 | 轨道中心与关键帧补偿 | 已实现 | 修正入帧与出帧位移 | `components/animation-workbench/PivotEditorPanel.vue` | [motion](../crates/app/src/desktop/motion/mod.rs) · [tests/transforms](../crates/app/src/tests/transforms.rs) |
| AN17 | 运动路径 | 部分实现 | 已支持首条变换轨道，补任意变换轨道切换 | `core/MotionPathOverlay.ts` | [workbench](../crates/app/src/desktop/workbench.rs) · [canvas](../crates/app/src/desktop/canvas.rs) · [tests/timeline](../crates/app/src/tests/timeline.rs) |
| AN18 | 洋葱皮 | 已实现 | 分别调节前后帧数与透明度，导出不含辅助层 | `core/OnionSkinOverlay.ts` | [workbench](../crates/app/src/desktop/workbench.rs) · [tests/timeline](../crates/app/src/tests/timeline.rs) |
| AN19 | 系统走跑预设 | 已实现 | 核对8套、40条轨道、部件及时间 | `presetAnimationCatalog.ts` | [motion](../crates/app/src/desktop/motion/mod.rs) · [tests/timeline](../crates/app/src/tests/timeline.rs) |
| AN20 | 自定义预设保存与套用 | 已实现 | 限定当前角色子树，按别名、名称及回退名绑定 | `utils/presetAnimationMapper.ts` | [motion](../crates/app/src/desktop/motion/mod.rs) · [tests/project](../crates/app/src/tests/project.rs) |
| AN21 | 预设缺失目标手动映射 | 部分实现 | 已报错，补逐个指定目标及同名覆盖确认 | `components/animation-workbench/AnimationListPanel.vue` | [motion](../crates/app/src/desktop/motion/mod.rs) |
| AN22 | 动画编辑草稿隔离 | 未实现 | 补保存退出、放弃修改、继续编辑，取消后不影响已保存场景 | `components/animation-workbench/AnimationWorkbench.vue` | [motion](../crates/app/src/desktop/motion/mod.rs) · [document](../crates/app/src/project/document.rs) |
| AN23 | 画布匹配轨道和回写当前帧 | 未实现 | 匹配所选部件，已有帧才回写，无帧时恢复插值姿态并提示 | `components/animation-workbench/AnimationWorkbench.vue` | [canvas](../crates/app/src/desktop/canvas.rs) · [tracks](../crates/app/src/desktop/motion/tracks.rs) |
| AN24 | 关键帧快捷键 | 部分实现 | 已有按钮，补工作台局部键盘操作与焦点隔离 | `components/animation-workbench/AnimationWorkbench.vue` | [tracks](../crates/app/src/desktop/motion/tracks.rs) · [desktop](../crates/app/src/desktop/mod.rs) |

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
| AU01 | 单段和本场缺失配音批量生成 | 已实现 | 配置HTTP服务，已配音条目应跳过 | `utils/ttsClient.ts` | [script](../crates/app/src/desktop/inspector/script.rs) · [playback](../crates/app/src/desktop/playback.rs) · [media](../crates/app/src/engine/media.rs) |
| AU02 | 本地HTTP协议与音色参数 | 部分实现 | 支持数字音色、语速、音量及Base64，核对错误响应与服务端时长 | `utils/ttsClient.ts` | [media](../crates/app/src/engine/media.rs) |
| AU03 | TTS提供者注册与激活 | 未实现 | 数据层补可切换的提供者注册接口 | `utils/ttsClient.ts` | [media](../crates/app/src/engine/media.rs) |
| AU04 | 无服务时的手动录音导入 | 已实现 | 读取时长、生成时间文件并可移除 | `components/screenplay/ScreenplayStream.vue` | [script](../crates/app/src/desktop/inspector/script.rs) · [media](../crates/app/src/engine/media.rs) |
| AU05 | 无配音时长估算 | 部分实现 | 基于字符数回退，补语速和标点规则 | `utils/ttsClient.ts` | [timeline](../crates/app/src/engine/timeline.rs) |
| AU06 | 语音时间文件与口型同步 | 部分实现 | 可读有声区间并分析停顿，补服务端精确分句时间对照 | `utils/ttsTiming.ts` | [timeline](../crates/app/src/engine/timeline.rs) · [media](../crates/app/src/engine/media.rs) · [tests/timeline](../crates/app/src/tests/timeline.rs) |
| AU07 | 配音、音效与配乐混音 | 已实现 | 检查同一时间点预览和导出三路声音 | `core/AudioController.ts` | [media](../crates/app/src/engine/media.rs) · [playback](../crates/app/src/desktop/playback.rs) |
| AU08 | 音频暂停续播与重新播放 | 已实现 | 暂停后恢复原位置，重新播放从头开始 | `core/AudioController.ts` | [media](../crates/app/src/engine/media.rs) |
| AU09 | 多轨配乐与场景段落范围 | 已实现 | 可选起止场景和剧本段、音量、循环及淡入淡出 | `components/screenplay/BGMManagerDialog.vue` | [assets](../crates/app/src/desktop/assets.rs) · [media](../crates/app/src/engine/media.rs) |
| AU10 | 字幕显示与清洗 | 部分实现 | 已跟随槽显示，补特殊分隔符和超长字幕验证 | `utils/slotUtils.ts` | [timeline](../crates/app/src/engine/timeline.rs) · [frame](../crates/app/src/render/frame.rs) |
| AU11 | 预览前音频准备 | 部分实现 | 已加载混音，补缺配音的提示和准备进度 | `components/screenplay/ScriptPreviewDialog.vue` | [playback](../crates/app/src/desktop/playback.rs) · [media](../crates/app/src/engine/media.rs) |

<a id="ex"></a>

## EX 视频导出与工作区

| 编号 | 功能 | 状态 | 当前边界或验收目标 | 上游 src | 本地实现、测试或落点 |
| --- | --- | --- | --- | --- | --- |
| EX01 | 整集MP4带音频导出 | 已实现 | 使用外部FFmpeg编码H.264和AAC，核对帧数及总时长 | `composables/useVideoExport.ts` | [playback](../crates/app/src/desktop/playback.rs) · [media](../crates/app/src/engine/media.rs) |
| EX02 | 导出分辨率、帧率与设置保存 | 部分实现 | 使用工程设置，补独立导出配置和预设 | `components/export/ExportConfirmDialog.vue` | [object](../crates/app/src/desktop/inspector/object.rs) · [media](../crates/app/src/engine/media.rs) |
| EX03 | 画质档位和硬件编码切换 | 未实现 | 当前固定libx264，补码率档位、硬件探测及回退 | `components/export/ExportConfirmDialog.vue` | [media](../crates/app/src/engine/media.rs) |
| EX04 | 字幕显隐、样式与预览 | 未实现 | 当前使用固定样式，补字体、字号、颜色、背景、宽度及底距 | `components/export/ExportConfirmDialog.vue` | [frame](../crates/app/src/render/frame.rs) · [playback](../crates/app/src/desktop/playback.rs) |
| EX05 | 项目水印开关 | 未实现 | 验证仅启用时出现在右下角 | `composables/useVideoExport.ts` | [media](../crates/app/src/engine/media.rs) · [frame](../crates/app/src/render/frame.rs) |
| EX06 | 导出进度与耗时 | 部分实现 | 有百分比，补阶段、场景、帧数、已用和预计剩余时间 | `components/export/ExportProgressDialog.vue` | [media](../crates/app/src/engine/media.rs) · [desktop](../crates/app/src/desktop/mod.rs) |
| EX07 | 取消导出 | 未实现 | 中止编码、清理临时文件并保留已有目标 | `components/export/ExportProgressDialog.vue` | [playback](../crates/app/src/desktop/playback.rs) · [media](../crates/app/src/engine/media.rs) |
| EX08 | 导出结果与重试 | 部分实现 | 已显示路径或错误，补大小、耗时、帧数、效率和重试 | `components/export/ExportResultDialog.vue` | [playback](../crates/app/src/desktop/playback.rs) |
| EX09 | 快捷键与焦点保护 | 部分实现 | 已有保存、撤销、播放、微调和删除，逐项核对文本输入焦点与组合键 | `composables/useInteraction.ts` | [desktop](../crates/app/src/desktop/mod.rs) · [canvas](../crates/app/src/desktop/canvas.rs) |
| EX10 | 面板缩放、折叠与全屏 | 部分实现 | 已有分栏，补布景全屏和面板状态恢复 | `components/SetupEditor.vue` | [desktop](../crates/app/src/desktop/mod.rs) · [panels](../crates/app/src/desktop/panels.rs) |
| EX11 | 错误提示与恢复 | 部分实现 | 有错误状态反馈，补独立面板异常后的恢复入口 | `components/common/ErrorBoundary.vue` | [desktop](../crates/app/src/desktop/mod.rs) |
| EX12 | 关于页面 | 未实现 | 补版本、来源和许可证信息入口 | `views/AboutPage.vue` | [desktop](../crates/app/src/desktop/mod.rs) |

## AnimationAgent 自有扩展

下表单独维护，不计入上游还原统计。部分实现按当前协作和自动化目标判断。

| 编号 | 能力 | 状态 | 已知边界与验证入口 |
| --- | --- | --- | --- |
| AA01 | .aaproj v2 | 已实现 | ZIP 内分场景 XML 和独立引用表。旧版 .aaproj 按约定不兼容。[封装](../crates/app/src/project/package.rs) · [XML](../crates/app/src/project/xml.rs) |
| AA02 | 外部素材变动提醒 | 已实现 | 相对路径优先，记录大小及 SHA-256，确认后刷新指纹。[存储测试](../crates/app/src/tests/storage.rs) |
| AA03 | .aapack 分享与估算 | 已实现 | 仅打包引用、按内容去重、支持完整包及基于共同工程的差量包。[打包](../crates/app/src/project/share.rs) |
| AA04 | 并发编辑保护 | 已实现 | 校验版本、独立场景合并、同场冲突拒绝覆盖。[提交](../crates/app/src/project/editor.rs) · [测试](../crates/app/src/tests/project.rs) |
| AA05 | 差量三方合并 | 已实现 | 场景整版选择，库条目冲突单独处理。取消、缺失素材、同名音频、时间文件、撤销与重做见[合并测试](../crates/app/src/tests/merge.rs)。原生对话框仍需手工复测。 |
| AA06 | 内置 Agent 与并行派发 | 部分实现 | 已接入 DeepSeek、langchain_rs 消息与提示模板、分场任务和批次写回。需做多场长任务及失败恢复实测。[内置 Agent](../crates/app/src/automation/agent.rs) |
| AA07 | 编辑器 MCP | 部分实现 | 有 list_scenes、read_scene、apply_commands。场景读写可用，精细轨道、素材操作和画面反馈仍有限。[工具](../crates/app/src/automation/mcp.rs) |
| AA08 | 外部 Agent 派发 MCP | 已实现 | delegate_scenes 仅向外部调用方开放。此轮未调用付费 API。[服务](../crates/app/src/automation/mcp.rs) |
| AA09 | 可选实体飞散 | 已实现 | aaFragments 默认关闭，开启后支持种子、自旋及重力。上游没有可比的碎片轨迹。[着色器](../crates/app/src/render/scene.wgsl) |
| AA10 | PNG 单帧输出 | 已实现 | 从桌面保存当前帧，验证与预览的相机和时间一致。[菜单](../crates/app/src/desktop/panels.rs) |
| AA11 | 特效插件 v1 / v2 / v3 | 已实现 | [接口和示例](effects/README.md)，支持节点分组、64 节点渲染图、嵌套引用与联动更新、跨工程对象匹配与重新绑定、独立插件导出、草稿与单节点实时预览、跨帧反馈异步预热、GPU 与磁盘检查点、独立节点尺寸、图前与图后对象采样、同帧循环检测、多输入无环图、插件 PNG、静态有界循环、1–8 遍滤镜、网格顶点位移与透明度、XML 变换、安装、停用、扫描、参数和依赖核对。保留旧轨道入口。 |
| AA12 | Windows 安装包 | 已实现 | [NSIS 构建与隔离验证](../packaging/windows/README.md)，标准 Release，提供内置 FFmpeg 和系统 FFmpeg 两种安装包。 |
| AA13 | 外部素材导入 | 部分实现 | [首批格式及验证](imports.md)，支持位图库、位图动画、分层栅格图及 [FLA/XFL 多场景与嵌套补间](imports.md#animate-stage)。已接入[矢量、形状补间、动态遮罩与引导线](imports.md#animate-vector)。[高级形状与纹理](imports.md#animate-advanced)已接入。复杂工程还原见 IM02b–d，不执行脚本。 |

## 验证范围与复测

- 从仓库根目录执行 `cargo test --workspace --locked --offline`。审计时 52 项测试通过。测试数量与清单条数没有一一对应关系。
- 执行 `cargo test --locked --offline pixel_reference -- --nocapture`。参考输入和误差范围见[校准记录](../crates/app/data/calibration/README.md)。五个时间点来自同一个独立组装的 PixiJS 场景，不能外推到完整播放器或任意显卡。
- [旧结构样例](../examples/legacy-stage.anime) 由本项目生成。上游自带 demo 的场景列表为空。还需非空的真实旧工程，覆盖人物、配音、镜头及多场连续演出。
- [特效与路径](../examples/effects-path.aaproj) 和[组合合成](../examples/group-effects.aaproj) 用于手工回放。检查首帧、中间帧、尾帧、倒拖和重复跳转，保存后重开再对比。
- 审计范围以源码中能识别的用户流程及类型枚举为界。上游 `types/screenplay.ts` 的 21 个 ActionType 对应 AC01–AC21，`types/animation.ts` 的 4 种轨道对应 AN05–AN08，11 个 DynamicEffectType 对应 FX01–FX11。FX12 单列多层合成。新增枚举值时补行，不复用已发出的编号。
