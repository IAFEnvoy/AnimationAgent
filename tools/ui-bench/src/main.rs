use aa_ui_bench::*;
fn main() {
    for heavy in [false, true] {
        let f = Fixture::new(heavy);
        println!(
            "stress={heavy} tree={} clips={} duration_ms={} messages={} paragraphs={}",
            f.tree.len(),
            f.clips.len(),
            f.duration(),
            f.messages.len(),
            f.paragraphs.len()
        );
    }
    for i in 0..4 {
        let hash = frame(i)
            .iter()
            .fold(2166136261u32, |h, b| (h ^ *b as u32).wrapping_mul(16777619));
        println!("frame {i} fnv32={hash:08x}");
    }
}
