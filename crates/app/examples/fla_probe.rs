//! Read-only probe for Animate ZIP/XFL archives and the bitmap records in the test pack.
use anyhow::{Context, Result, ensure};

use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Cursor, Read},
};
#[path = "../src/project/imports/fla_data.rs"]
mod fla_data;
use fla_data::{cache, unpack};

fn main() -> Result<()> {
    let path = std::env::args_os()
        .nth(1)
        .context("expected .fla or .zip containing one FLA")?;
    let file = File::open(&path)?;
    let files = if std::path::Path::new(&path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
    {
        let mut outer = zip::ZipArchive::new(file)?;
        let names: Vec<_> = outer
            .file_names()
            .filter(|n| n.to_ascii_lowercase().ends_with(".fla"))
            .map(String::from)
            .collect();
        ensure!(names.len() == 1, "expected exactly one FLA");
        let mut data = vec![];
        outer
            .by_name(&names[0])?
            .take(134217729)
            .read_to_end(&mut data)?;
        ensure!(data.len() <= 134217728, "FLA too large");
        unpack(Cursor::new(data))?
    } else {
        unpack(file)?
    };
    ensure!(files.contains_key("DOMDocument.xml"), "no XFL document");
    let mut count = [0; 3];
    let mut total = 0;
    for (name, bytes) in &files {
        if name == "DOMDocument.xml" || name.starts_with("LIBRARY/") && name.ends_with(".xml") {
            let doc = roxmltree::Document::parse(std::str::from_utf8(bytes)?)?;
            let nodes = |tag: &'static str| doc.descendants().filter(move |n| n.has_tag_name(tag));
            println!(
                "{name}: layers={} keyframes={} instances={} fills={:?}",
                nodes("DOMLayer").count(),
                nodes("DOMFrame").count(),
                nodes("DOMBitmapInstance").count(),
                nodes("BitmapFill")
                    .filter_map(|n| n.attribute("bitmapPath"))
                    .collect::<Vec<_>>()
            );
            for bitmap in nodes("DOMBitmapItem") {
                let key = format!(
                    "bin/{}",
                    bitmap.attribute("bitmapDataHRef").context("no cache")?
                );
                let data = files.get(&key).context("missing cache")?;
                let src = format!("LIBRARY/{}", bitmap.attribute("href").unwrap_or_default());
                let embedded = files.contains_key(&src);
                if embedded {
                    count[0] += 1;
                }
                if data.starts_with(&[255, 216]) {
                    count[1] += 1;
                    continue;
                }
                let (w, h, pixels) = cache(data).with_context(|| key.clone())?;
                total += pixels.len();
                ensure!(total <= 1024 * 1024 * 1024, "decoded budget exceeded");
                count[2] += 1;
                if !embedded {
                    println!(
                        "{} {w}x{h} raw={:x}",
                        bitmap.attribute("name").unwrap_or_default(),
                        Sha256::digest(pixels)
                    );
                }
            }
        }
    }
    println!(
        "library images={}, JPEG headers={}, decoded DAT={}",
        count[0], count[1], count[2]
    );
    Ok(())
}
