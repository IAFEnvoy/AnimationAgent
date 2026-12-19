use anyhow::{Context, Result, ensure};
use flate2::read::ZlibDecoder;
use std::{collections::BTreeMap, io::Read};
use zip::read::read_zipfile_from_stream;
pub fn unpack(mut stream: impl Read) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut files = BTreeMap::new();
    let mut budget = 256 * 1024 * 1024;
    while let Some(mut entry) = read_zipfile_from_stream(&mut stream)? {
        let mut bytes = vec![];
        ensure!(
            files.len() < 4096 && entry.size() <= budget,
            "archive budget exceeded"
        );
        entry.by_ref().take(budget + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 == entry.size(), "entry size mismatch");
        budget -= entry.size();
        let key = entry.name().to_owned();
        if let Some(old) = files.insert(key.clone(), bytes) {
            ensure!(
                key == "mimetype" && old == files[&key],
                "conflicting duplicate {key}"
            );
        }
    }
    Ok(files)
}

pub fn cache(data: &[u8]) -> Result<(usize, usize, Vec<u8>)> {
    ensure!(
        data.len() >= 26 && data.starts_with(&[3, 5]) && data[25] == 1,
        "unsupported cache"
    );
    let word = |i| u16::from_le_bytes([data[i], data[i + 1]]) as usize;
    let (w, h) = (word(4), word(6));
    ensure!(
        w > 0 && h > 0 && w * h <= 16777216 && word(2) == 4 * w,
        "invalid geometry"
    );
    let mut compressed = vec![];
    let mut i = 26;
    while i < data.len() {
        ensure!(i + 2 <= data.len(), "short block");
        let n = word(i);
        i += 2;
        compressed.extend_from_slice(data.get(i..i + n).context("invalid block")?);
        i += n;
    }
    let mut raw = vec![];
    let mut decoder = ZlibDecoder::new(compressed.as_slice());
    decoder
        .by_ref()
        .take((w * h * 4 + 1) as u64)
        .read_to_end(&mut raw)?;
    ensure!(
        raw.len() == w * h * 4 && decoder.total_in() == compressed.len() as u64,
        "invalid bitmap"
    );
    Ok((w, h, raw))
}
