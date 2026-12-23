//! Compile the editable track into an ordinary self-contained graph directory.
use super::*;
use std::fmt::Write;

#[derive(Clone)]
pub struct Identity {
    pub id: String,
    pub name: String,
    pub version: String,
}
fn attr(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\r', "&#13;")
        .replace('\n', "&#10;")
        .replace('\t', "&#9;")
}
impl Plugin {
    pub fn graph_family(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        hash.update(self.wgsl.as_bytes());
        for p in &self.graph.pictures {
            hash.update(p.file.as_bytes());
            hash.update(Sha256::digest(&p.bytes));
        }
        format!("{:x}", hash.finalize())
    }
    pub fn export_graph(
        &self,
        base: &Path,
        identity: &Identity,
        q: &V,
        rows: &V,
    ) -> Result<PathBuf> {
        ensure!(self.profile == "graph", "仅可导出渲染图");
        self.graph.plan(rows)?;
        let id = identity.id.trim();
        let version = identity.version.trim();
        let name = identity.name.trim();
        ensure!(id != self.id, "请使用独立的新 ID");
        ensure!(
            id.contains('.')
                && [id, version].iter().all(|s| !s.is_empty()
                    && s.len() <= 96
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                    && !s.ends_with('.')),
            "ID 需包含点，版本和 ID 仅支持英文、数字、点、横线及下划线"
        );
        let dest = base.join(format!("{id}-{version}"));
        ensure!(
            !dest.try_exists()?,
            "目标目录已存在，请修改版本或选择其他位置"
        );
        let mut xml = format!(
            r#"<effect api="1" profile="graph" kind="graph" id="{id}" name="{}" version="{version}" editable="{}""#,
            attr(name),
            self.graph.editable
        );
        let source = roxmltree::Document::parse(&self.xml)?;
        for field in ["segments", "aspect", "density"] {
            if let Some(value) = source.root_element().attribute(field) {
                write!(xml, r#" {field}="{}""#, attr(value))?;
            }
        }
        if let Some(d) = q["duration"].as_f64() {
            write!(xml, r#" duration="{d}""#)?;
        }
        xml.push_str(">\n");
        for f in &self.fields {
            let value = f.value(&q["values"], false);
            write!(
                xml,
                r#"  <param key="{}" label="{}" type="float" slot="{}" min="{}" max="{}" default="{value}""#,
                f.key,
                attr(&f.label),
                f.slot,
                f.min,
                f.max
            )?;
            if !f.options.is_empty() {
                write!(xml, r#" options="{}""#, attr(&f.options.join(",")))?;
            }
            xml.push_str("/>\n");
        }
        for key in &self.graph.resources {
            writeln!(xml, r#"  <texture id="{key}"/>"#)?;
        }
        for row in rows.as_array().context("缺少节点")? {
            let inputs = crate::timeline::arr(row, "inputs")
                .iter()
                .filter_map(V::as_str)
                .collect::<Vec<_>>();
            ensure!(
                inputs.iter().all(|s| !s.contains(',') && s.trim() == *s),
                "输入 ID 含逗号或首尾空格，无法写入插件清单"
            );
            write!(
                xml,
                r#"  <pass id="{}" inputs="{}""#,
                st(row, "id"),
                attr(&inputs.join(","))
            )?;
            for k in ["width", "height", "scale", "op", "amount", "left", "top"] {
                if let Some(x) = row[k].as_f64() {
                    write!(xml, r#" {k}="{x}""#)?;
                }
            }
            for (i, _) in inputs.iter().enumerate() {
                let hint = &row["bindings"][i.to_string()];
                if hint.is_object() {
                    for k in ["name", "type", "alias"] {
                        write!(xml, r#" {k}{i}="{}""#, attr(st(hint, k)))?;
                    }
                }
            }
            if !st(row, "group").is_empty() {
                write!(xml, r#" group="{}""#, attr(st(row, "group")))?;
            }
            xml.push_str("/>\n");
        }
        xml.push_str("</effect>\n");
        let tmp = tempfile::tempdir_in(base)?;
        fs::write(tmp.path().join("effect.xml"), xml)?;
        fs::write(tmp.path().join("effect.wgsl"), &self.wgsl)?;
        for pic in &self.graph.pictures {
            fs::write(tmp.path().join(&pic.file), &pic.bytes)?;
        }
        // The public loader validates size, schema, shader and PNGs before publication.
        let check = Plugin::read(tmp.path())?;
        ensure!(
            check.id == id && check.version == version && check.name == name,
            "导出信息不匹配"
        );
        fs::rename(tmp.path(), &dest)?;
        Ok(dest)
    }
}
