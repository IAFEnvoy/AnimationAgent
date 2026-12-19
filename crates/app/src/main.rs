use anyhow::Result;
fn main() -> Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    aa_core::bridge::invoke("editor", 0, &args, |_, _| Ok(()))
}
