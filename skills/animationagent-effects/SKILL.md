---
name: animationagent-effects
description: 创建、安装、调试和交付 AnimationAgent 的 XML 与 WGSL 特效插件，包括像素滤镜、网格变形和多遍节点效果。
---

# 制作特效插件

先确认效果作用于单个对象还是组合、是否需要透明边缘和多次采样。简单调色优先用 v1；网格变形用 v2；分叉、合并、多遍处理用 v3。只在用户选定的工作目录创建新插件，不直接改安装目录或已安装的摘要目录。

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
4. 多遍效果参考安装目录的 `effects/soft_light`。v3 按声明顺序执行 1–64 个 pass，只引用已声明的输入，最后一个 pass 输出结果；所有节点都应连到最终输出。
5. 修改已交付插件后升级版本并重新安装，执行「重新扫描并刷新预览」「核对工程依赖」。分享包只保存引用，向协作者另行提供对应版本完整插件目录，包含声明的贴图。
