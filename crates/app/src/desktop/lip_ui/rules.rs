//! 纯文本识别嘴部名称与嘴型标签，不依赖工程内其他模块。

const MOUTH_EN: &[&str] = &[
    "mouth", "mouths", "lip", "lips", "muzzle", "jaw", "jaws", "oral",
];
const MOUTH_ZH: &[&str] = &[
    "说话", "嘴", "唇", "口腔", "口型", "口部", "嘴部", "唇部", "双唇",
];

const POSES: &[(&str, &[&str], &[&str])] = &[
    (
        "rest",
        &[
            "rest", "silence", "resting", "neutral", "default", "idle", "relaxed",
        ],
        &[
            "待机", "静止", "静息", "休息", "默认", "自然", "常态", "放松", "复位",
        ],
    ),
    (
        "open",
        &["open", "a", "ai", "ah", "opened", "opening"],
        &["张开", "张嘴", "张口", "开口", "打开", "微张", "半开"],
    ),
    (
        "wide",
        &[
            "wide",
            "e",
            "ee",
            "smile",
            "wider",
            "widest",
            "widened",
            "widening",
            "stretch",
            "stretched",
        ],
        &["横嘴", "张大", "大张", "咧开", "咧嘴", "拉宽", "宽阔"],
    ),
    (
        "round",
        &[
            "round", "u", "rounded", "rounding", "circle", "circular", "pucker", "puckered", "o",
            "oh", "ooh", "oo",
        ],
        &[
            "圆", "圆形", "圆唇", "嘟嘴", "撅嘴", "噘嘴", "撮嘴", "哦", "喔", "欧",
        ],
    ),
    (
        "closed",
        &[
            "closed", "mbp", "m", "b", "p", "close", "shut", "sealed", "seal", "clench",
            "clenched", "pressed", "press",
        ],
        &[
            "闭唇", "闭合", "闭嘴", "闭口", "合拢", "合上", "紧闭", "抿嘴", "闭紧",
        ],
    ),
];

/// 识别中英文嘴部名称；英文只按完整单词匹配。
pub(super) fn is_mouth(name: &str) -> bool {
    let ws = words(name);
    if MOUTH_EN.iter().any(|t| ws.iter().any(|w| w.as_str() == *t)) {
        return true;
    }
    let s = name.to_ascii_lowercase();
    MOUTH_ZH.iter().any(|t| s.contains(t))
        || s.split(|c: char| !c.is_alphanumeric()).any(|p| p == "口")
}

/// 返回 rest/open/wide/round/closed；命中多个不同类别时返回 None。
pub(super) fn pose(label: &str) -> Option<&'static str> {
    let ws = words(label);
    let s = label.to_ascii_lowercase();
    let mut found = None;
    for &(name, en, zh) in POSES {
        if en.iter().any(|t| ws.iter().any(|w| w.as_str() == *t))
            || zh.iter().any(|t| s.contains(t))
        {
            match found {
                Some(prev) if prev != name => return None,
                _ => found = Some(name),
            }
        }
    }
    found
}

// 英文按分隔符、数字和驼峰边界切成小写单词；中文不参与英文匹配。
fn words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut prev: Option<char> = None;
    for ch in s.chars() {
        if ch.is_ascii_alphabetic() {
            if matches!(prev, Some(p) if p.is_ascii_lowercase() && ch.is_ascii_uppercase())
                && !cur.is_empty()
            {
                out.push(std::mem::take(&mut cur));
            }
            cur.push(ch.to_ascii_lowercase());
            prev = Some(ch);
        } else {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            prev = None;
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouth_names() {
        for name in [
            "mouth",
            "Mouth_Open",
            "upperLip",
            "lip_sync",
            "LIPS",
            "jaw",
            "嘴巴",
            "口型_01",
            "唇部",
            "口",
        ] {
            assert!(is_mouth(name), "{name}");
        }
        for name in ["slipper", "lipstick", "mouthpiece", "接口", "窗口", "hello"] {
            assert!(!is_mouth(name), "{name}");
        }
    }

    #[test]
    fn poses() {
        let cases = [
            ("rest", "rest"),
            ("neutral_pose", "rest"),
            ("silence", "rest"),
            ("默认", "rest"),
            ("open", "open"),
            ("ai", "open"),
            ("mouth_open", "open"),
            ("张开嘴", "open"),
            ("wide", "wide"),
            ("横嘴", "wide"),
            ("round", "round"),
            ("O", "round"),
            ("嘟嘴", "round"),
            ("闭嘴", "closed"),
            ("Closed", "closed"),
            ("闭唇", "closed"),
        ];
        for (label, want) in cases {
            assert_eq!(pose(label), Some(want), "{label}");
        }
        for label in [
            "open_wide",
            "open closed",
            "rest_round",
            "hello",
            "slipper",
            "接口",
        ] {
            assert_eq!(pose(label), None, "{label}");
        }
    }
}
