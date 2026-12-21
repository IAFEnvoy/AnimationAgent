//! Typed XML used by AnimationAgent projects and screenplay documents.
//!
//! The representation intentionally keeps the JSON value model: objects, arrays,
//! strings, numbers, booleans and null are encoded as explicit elements. Unknown
//! extension fields therefore survive a decode/encode round trip without a second
//! parser or a second schema.
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use roxmltree::Node;
use serde_json::Value as V;

fn string(s: &str, out: &mut String) {
    if s.chars()
        .any(|c| matches!(c,'\0'..='\u{8}'|'\u{b}'..='\u{1f}'|'\u{fffe}'|'\u{ffff}'))
    {
        out.push_str("<base64>");
        STANDARD.encode_string(s, out);
        out.push_str("</base64>");
    } else {
        out.push_str("<string>");
        out.push_str(
            &s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;"),
        );
        out.push_str("</string>");
    }
}

fn emit(v: &V, out: &mut String) {
    match v {
        V::Object(m) => {
            out.push_str("<object>");
            for (k, v) in m {
                out.push_str("<field>");
                string(k, out);
                emit(v, out);
                out.push_str("</field>")
            }
            out.push_str("</object>")
        }
        V::Array(a) => {
            out.push_str("<array>");
            for x in a {
                emit(x, out)
            }
            out.push_str("</array>")
        }
        V::String(s) => string(s, out),
        V::Bool(b) => out.push_str(if *b { "<true/>" } else { "<false/>" }),
        V::Number(n) => out.push_str(&format!("<number>{n}</number>")),
        V::Null => out.push_str("<null/>"),
    }
}

pub fn encode(v: &V) -> String {
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    emit(v, &mut s);
    s
}

fn parse(n: Node<'_, '_>, depth: usize) -> Result<V> {
    ensure!(depth < 128, "XML 嵌套过深");
    let text = n.text().unwrap_or_default();
    let kids = n.children().filter(Node::is_element);
    Ok(match n.tag_name().name() {
        "object" => {
            let mut m = serde_json::Map::new();
            for field in kids {
                let mut pair = field.children().filter(Node::is_element);
                let V::String(key) = parse(pair.next().context("缺少键")?, depth + 1)? else {
                    bail!("无效字段名")
                };
                let value = parse(pair.next().context("缺少值")?, depth + 1)?;
                ensure!(
                    pair.next().is_none() && m.insert(key, value).is_none(),
                    "重复或无效字段"
                );
            }
            V::Object(m)
        }
        "array" => V::Array(kids.map(|v| parse(v, depth + 1)).collect::<Result<_>>()?),
        "string" => V::String(text.into()),
        "base64" => V::String(String::from_utf8(STANDARD.decode(text)?)?),
        "number" => V::Number(text.parse()?),
        "true" => V::Bool(true),
        "false" => V::Bool(false),
        "null" => V::Null,
        _ => bail!("未知 XML 类型"),
    })
}

pub fn decode(s: &str) -> Result<V> {
    let doc = roxmltree::Document::parse_with_options(
        s,
        roxmltree::ParsingOptions {
            nodes_limit: 4_000_000,
            ..Default::default()
        },
    )?;
    parse(doc.root_element(), 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extension_values_and_control_characters_roundtrip() -> Result<()> {
        let value = json!({
            "plain": "中文 <&> 🐈",
            "control": "a\u{0}b",
            "nested": {"array": [null, true, false, 3.75, -1]},
        });
        assert_eq!(decode(&encode(&value))?, value);
        Ok(())
    }
}
