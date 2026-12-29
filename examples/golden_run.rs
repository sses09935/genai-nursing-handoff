//! 使用本機安裝的推論程式；固定資料，輸出到新目錄。
use handoff_core::golden;
fn main() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let out = args.next().ok_or("請指定新的結果目錄")?;
    if args.next().is_some() {
        return Err("只能提供新的結果目錄".into());
    }
    let site = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let r = golden::run_batch(site, std::path::Path::new(&out))?;
    println!("{}", r["summary"]);
    Ok(())
}
