fn main() -> anyhow::Result<()> {
    let found = tokio::runtime::Runtime::new()?.block_on(desk_updater::check())?;
    println!("Available update: {found:?}");
    Ok(())
}
