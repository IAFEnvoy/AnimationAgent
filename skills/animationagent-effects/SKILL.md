---
name: animationagent-effects
description: 创建、安装、调试和交付 AnimationAgent 的 XML 与 WGSL 特效插件，包括像素滤镜、网格变形和多遍节点效果。
---

# 制作特效插件

所有模板统一 `api="1"`，`profile` 取 `basic`（默认）、`extended` 或 `graph`。先确认效果作用于单个对象还是组合、是否需要透明边缘和多次采样。简单调色优先用 basic；网格变形用 extended；分叉、合并、多遍处理用 graph。只在用户选定的工作目录创建新插件，不直接改安装目录或已安装的摘要目录。

## 最小可用示例：灰度混合

创建 `gray_mix` 文件夹，包含以下两个 UTF-8 文件。交付时换成自己的唯一 ID 和版本。

`effect.xml`：

```xml
<effect api="1" id="org.example.graymix" version="1.0.0" name="灰度混合" kind="pixel" padding="0">
  <param key="amount" label="强度" type="float" slot="0" min="0" max="1" default="0.8"/>
</effect>
```

`effect.wgsl`：

```wgsl
fn aa_effect(color: vec4f, uv: vec2f, ctx: AaContext) -> vec4f {
    let y = dot(color.rgb, vec3f(0.2126, 0.7152, 0.0722));
    return vec4f(mix(color.rgb, vec3f(y), ctx.params[0].x), color.a);
}
```

`slot="0"` 对应 `ctx.params[0].x`。输入颜色已预乘 Alpha；不要再次乘透明度，也不要把透明像素变成不透明背景。不要在插件里重新声明宿主的类型、绑定或入口。

## 安装与验收

1. 「命令 → 特效插件 → 安装插件目录」，选中直接包含这两个文件的文件夹。核对名称、版本与路径后启用。
2. 在画布上选择对象或实体组合，添加特效轨道并选「灰度混合」。强度 0 应为原图，1 应完全去色。检查透明边缘、半透明区域、演出预览和导出首帧。
3. 编译失败先检查 XML 属性、入口签名及参数槽。安装版的 `references/` 提供宿主 WGSL 参考：`host.wgsl`、`abi2.wgsl`、`pixel.wgsl`、`mesh.wgsl`、`graph.wgsl`。这些是接口参考，不要把它们拼入插件文件。
4. 多遍效果参考安装目录的 `effects/soft_light`。graph 按声明顺序执行 1–64 个 pass，只引用已声明的输入，最后一个 pass 输出结果；所有节点都应连到最终输出。
5. 修改已交付插件后升级版本并重新安装，执行「重新扫描并刷新预览」「核对工程依赖」。分享包只保存引用，向协作者另行提供对应版本完整插件目录，包含声明的贴图。

## 从模板开始

相对本 Skill 目录，复制下列整个文件夹到新的工作目录，先改 XML 的 `id`、`name`，保留两个固定文件名。先验收原版，再一次只改一个参数或入口。

- [gray_mix](templates/gray_mix/effect.xml)：basic，配套 [像素入口](templates/gray_mix/effect.wgsl) 与上例一致。用纯红测试，强度 1 的 RGB 应接近 (54,54,54)。
- [bend](templates/bend/effect.xml)：extended，[网格入口](templates/bend/effect.wgsl) 返回水平、垂直像素位移和透明度系数。上下边保持原位，中线默认右移 8 像素。边缘被切先核对 `padding` 能否覆盖最大位移；折线明显再增加 `segments`。
- [invert_mix](templates/invert_mix/effect.xml)：graph，[节点入口](templates/invert_mix/effect.wgsl) 通过 `ctx.grid.x/y` 读取 op 和 amount。第一遍反色，第二遍把原图与反色结果混合。把第二遍 amount 分别设 0 和 1 验证两端；若第二路为空，核对 `inputs` 顺序，`aa_input(1u, uv)` 是第二路，不是编号为 1 的 pass。

## 排错顺序

- 找不到插件：确认选的是模板子目录而非 `templates`，检查实际扩展名、UTF-8、启用状态和重复 ID。
- 编译失败：先恢复模板入口，逐项核对 `api` 与 `kind`，再恢复自定义函数。参数无响应时按 slot 从 0 起每四项映射到一个 vec4 的 xyzw，别把 slot 当数组下标。
- 预览正常但协作者导出失败：对照工程依赖的 ID、版本、摘要及启用状态。相同版本也可能内容不同；恢复原包或明确迁移后另存工程，不手改摘要。
