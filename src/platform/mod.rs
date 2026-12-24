#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;
#[cfg(not(any(target_os = "macos", windows)))]
compile_error!("dellctl supports macOS and Windows only");
pub fn require_unambiguous(interfaces: usize, physical: usize) -> anyhow::Result<()> {
    anyhow::ensure!(interfaces == 1 && physical == 1,
        "Ambiguous/unsupported topology ({interfaces} interfaces, {physical} physical monitors); use extended desktop with one target per logical display");
    Ok(())
}
