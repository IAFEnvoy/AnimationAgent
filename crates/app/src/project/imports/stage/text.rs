//! XFL text runs retain their source faces, even when the local family is substituted.
use super::*;
use std::sync::OnceLock;

pub(super) fn aliases(root: Node) -> HashMap<String, String> {
    root.descendants()
        .filter(|x| x.has_tag_name("DOMFontItem"))
        .filter_map(|x| {
            let name = x.attribute("name")?;
            let family = x.attribute("font").or_else(|| x.attribute("fontName"))?;
            Some((name.trim_end_matches('*').to_owned(), family.to_owned()))
        })
        .collect()
}
fn fonts() -> &'static HashMap<String, String> {
    static FONTS: OnceLock<HashMap<String, String>> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut db = cosmic_text::fontdb::Database::new();
        db.load_system_fonts();
        let mut names = HashMap::new();
        for f in db.faces() {
            let Some((family, _)) = f.families.first() else {
                continue;
            };
            for name in f.families.iter().map(|v| &v.0).chain([&f.post_script_name]) {
                names
                    .entry(name.to_lowercase())
                    .or_insert_with(|| family.clone());
            }
        }
        for family in ["LXGW WenKai", "Ma Shan Zheng", "ZCOOL QingKe HuangYou"] {
            names.insert(family.to_lowercase(), family.into());
        }
        names
    })
}
fn resolve(face: &str, installed: &HashMap<String, String>) -> String {
    let key = face.to_lowercase();
    if let Some(name) = installed.get(&key) {
        return name.clone();
    }
    let base = key.split('-').next().unwrap_or_default();
    let family = match base {
        "微软雅黑" | "microsoftyahei" | "_sans" => "Microsoft YaHei",
        "宋体" | "_serif" => "SimSun",
        "黑体" => "SimHei",
        "楷体" | "kaiti_gb2312" => "KaiTi",
        "_typewriter" => "Consolas",
        "arialmt" => "Arial",
        "timesnewromanpsmt" => "Times New Roman",
        "lxgwwenkai" => "LXGW WenKai",
        "mashanzheng" => "Ma Shan Zheng",
        "zcoolqingkehuangyou" => "ZCOOL QingKe HuangYou",
        _ => base,
    };
    [
        family,
        "Microsoft YaHei",
        "Noto Sans CJK SC",
        "Noto Sans SC",
        "LXGW WenKai",
    ]
    .iter()
    .find_map(|f| installed.get(&f.to_lowercase()))
    .cloned()
    .unwrap_or_default()
}
impl Builder<'_> {
    pub(super) fn text(&mut self, el: Node, o: &mut V) -> Result<()> {
        let mut content = String::new();
        let mut runs = vec![];
        for characters in el.descendants().filter(|v| v.has_tag_name("characters")) {
            let text = characters
                .children()
                .filter(|c| c.is_text())
                .filter_map(|c| c.text())
                .collect::<String>()
                .replace("\r\n", "\n")
                .replace('\r', "\n");
            if text.is_empty() {
                continue;
            }
            self.spend(1 + text.len() / 256)?;
            ensure!(
                runs.len() < 4096 && content.len() + text.len() <= 1024 * 1024,
                "Animate 文本段或长度超限"
            );
            let run = characters
                .ancestors()
                .find(|v| v.has_tag_name("DOMTextRun"))
                .unwrap_or(el);
            let style = run
                .descendants()
                .find(|v| v.has_tag_name("DOMTextAttrs"))
                .unwrap_or(run);
            let source = style.attribute("face").unwrap_or("Microsoft YaHei").trim();
            ensure!(source.len() <= 1024, "字体名称过长");
            let face = self
                .font_aliases
                .get(source.trim_end_matches('*'))
                .map(String::as_str)
                .unwrap_or(source);
            ensure!(face.len() <= 1024, "字体别名过长");
            let family = resolve(face, fonts());
            let lower = face.to_lowercase();
            let bold = style
                .attribute("bold")
                .map_or(lower.contains("bold") || lower.contains("black"), |v| {
                    v == "true"
                });
            let italic = style
                .attribute("italic")
                .map_or(lower.contains("italic") || lower.contains("oblique"), |v| {
                    v == "true"
                });
            if !source.eq_ignore_ascii_case(&family) && self.stage.notes.len() < 64 {
                self.warn(&format!(
                    "字体替换：{} → {family}",
                    source.chars().take(80).collect::<String>()
                ));
            }
            let size = num(style, "size", 16.).clamp(1., 500.);
            let align = match style.attribute("alignment") {
                Some("right") => "right",
                Some("center") => "center",
                Some("justify") => "justify",
                _ => "left",
            };
            let mut span = json!({
                "sourceFace":source,
                "underline":style.attribute("underline")==Some("true"),
                "fontFamily":family,
                "fontSize":size,
                "fontWeight":if bold{"bold"}else{"normal"},
                "fontStyle":if italic{"italic"}else{"normal"},
                "color":style.attribute("fillColor").unwrap_or("#000000"),
                "fillAlpha":num(style,"alpha",num(style,"fillAlpha",1.)).clamp(0.,1.),
                "letterSpacing":num(style,"letterSpacing",0.).clamp(-size,500.),
                "lineHeight":(size*1.2+num(style,"lineSpacing",0.)).clamp(1.,2048.),
                "align":align
            });
            if runs.is_empty() {
                o.as_object_mut()
                    .unwrap()
                    .extend(span.as_object().unwrap().clone());
            }
            content.push_str(&text);
            span["text"] = json!(text);
            runs.push(span);
        }
        o["content"] = json!(content);
        o["aaTextRuns"] = V::Array(runs);
        o["strokeThickness"] = json!(0);
        o["wordWrap"] = json!(
            el.attribute("lineType") != Some("single line")
                && el.attribute("wordWrap") != Some("false")
        );
        o["wordWrapWidth"] = o["width"].clone();
        o["aaTextTop"] = json!(true);
        if matches!(
            el.attribute("orientation"),
            Some("verticalLeftToRight" | "verticalRightToLeft" | "vertical")
        ) {
            o["writingMode"] = json!("vertical");
            self.warn("竖排文本按首段字形排版");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn font_alias_and_missing_face_fallback_are_deterministic() {
        let names = HashMap::from([
            ("simsun".into(), "SimSun".into()),
            ("lxgw wenkai".into(), "LXGW WenKai".into()),
        ]);
        assert_eq!(resolve("宋体", &names), "SimSun");
        assert_eq!(resolve("UnknownPS-Bold", &names), "LXGW WenKai");
        assert_eq!(resolve("SimSun-Italic", &names), "SimSun");
    }
    #[test]
    fn import_rich_runs_color_and_filter_stack() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        fs::write(
            tmp.path().join("DOMDocument.xml"),
            r##"<DOMDocument frameRate="24">
        <fonts><DOMFontItem name="title" font="LXGWWenKai-Regular"/></fonts>
        <timelines><DOMTimeline name="Text"><layers><DOMLayer><frames>
        <DOMFrame index="1" duration="2"><elements><DOMStaticText name="caption" width="320" height="80">
        <textRuns><DOMTextRun><characters>第一行&#13;</characters><textAttrs><DOMTextAttrs face="title*" size="18" alignment="right" fillColor="#ff0000"/></textAttrs></DOMTextRun>
        <DOMTextRun><characters>Blue</characters><textAttrs><DOMTextAttrs face="MissingFont-BoldItalic" size="32" fillColor="#0000ff" alpha="0.5" letterSpacing="2" underline="true"/></textAttrs></DOMTextRun></textRuns>
        <color><Color redMultiplier="0.5" greenOffset="10" alphaMultiplier="0.75"/></color>
        <filters><DropShadowFilter distance="5" angle="90" alpha="0.4" color="#123456"/><BlurFilter blurX="4" blurY="2"/><GlowFilter color="#ff0088" strength="2"/><AdjustColorFilter brightness="25" saturation="-50"/><BevelFilter enabled="false"/></filters>
        </DOMStaticText></elements></DOMFrame></frames></DOMLayer></layers></DOMTimeline></timelines></DOMDocument>"##,
        )?;
        let mut batch = Batch::default();
        batch.xfl(tmp.path())?;
        let stage = &batch.stages[0];
        let o = arr(&stage.scene["setup"], "objects")
            .iter()
            .find(|o| o["name"] == "caption")
            .unwrap();
        let runs = arr(o, "aaTextRuns");
        assert_eq!(runs.len(), 2);
        assert_eq!(o["content"], "第一行\nBlue");
        assert_eq!(o["fontFamily"], "LXGW WenKai");
        assert_eq!(o["align"], "right");
        assert_eq!(o["color"], "#800a00");
        assert_eq!(runs[1]["sourceFace"], "MissingFont-BoldItalic");
        assert_eq!(runs[1]["fontWeight"], "bold");
        assert_eq!(runs[1]["fontStyle"], "italic");
        assert_eq!(runs[1]["color"], "#000aff");
        assert_eq!(runs[1]["underline"], true);
        assert_eq!(n(&runs[1], "fillAlpha", 0.), 0.5);
        assert!(stage.notes.iter().any(|s| s.contains("MissingFont")));
        assert_eq!(n(o, "alpha", 0.), 0.75);
        assert_eq!(o["dropShadowColor"], "#123456");
        assert!((n(o, "dropShadowAngle", 0.) - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        assert_eq!(n(&o["aaColorGrade"], "saturation", 0.), 0.5);
        assert_eq!(arr(o, "initialAnimations").len(), 1);
        let tracks = arr(&o["animations"]["xfl"], "tracks");
        assert_eq!(
            tracks
                .iter()
                .map(|t| st(t, "trackType"))
                .collect::<Vec<_>>(),
            ["visibility", "effect", "effect", "effect"]
        );
        assert_eq!(tracks[3]["effectParams"]["type"], "glow");
        Ok(())
    }
}
