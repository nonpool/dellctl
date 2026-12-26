use anyhow::{bail, Context, Result};
use fs2::FileExt;
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

pub fn config_path() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("DELLCTL_CONFIG").filter(|v| !v.is_empty()) {
        let path = PathBuf::from(path);
        return Ok(if path.is_absolute() {
            path
        } else {
            std::env::current_dir()?.join(path)
        });
    }
    #[cfg(windows)]
    {
        let local = cache_dir()?.join("hotkeys.json");
        if local.try_exists()? {
            return Ok(local);
        }
    }
    #[cfg(windows)]
    let base = dirs::config_dir().context("Cannot find APPDATA")?;
    #[cfg(not(windows))]
    let base = dirs::home_dir()
        .context("Cannot find home directory")?
        .join(".config");
    Ok(base.join("dellctl/hotkeys.json"))
}
pub fn cache_dir() -> Result<PathBuf> {
    #[cfg(windows)]
    let base = dirs::cache_dir().context("Cannot find LOCALAPPDATA")?;
    #[cfg(not(windows))]
    let base = dirs::home_dir()
        .context("Cannot find home directory")?
        .join(".cache");
    Ok(base.join("dellctl"))
}
pub fn atomic_write(path: &Path, data: &[u8]) -> Result<()> {
    let parent = path.parent().context("Path has no parent")?;
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(data)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}
pub struct BusLock(File);
fn open_lock(path: &Path) -> Result<File> {
    fs::create_dir_all(path.parent().context("Lock has no parent")?)?;
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    Ok(options.open(path)?)
}
impl BusLock {
    pub fn acquire() -> Result<Self> {
        Self::at(&cache_dir()?.join("ddc.lock"))
    }
    pub fn at(path: &Path) -> Result<Self> {
        let file = open_lock(path)?;
        let start = Instant::now();
        loop {
            match file.try_lock_exclusive() {
                Ok(()) => return Ok(Self(file)),
                Err(e) if e.raw_os_error() == fs2::lock_contended_error().raw_os_error() => {
                    if start.elapsed() >= Duration::from_secs(20) {
                        bail!("Another dellctl command is busy");
                    }
                    thread::sleep(Duration::from_millis(50));
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
    pub fn try_at(path: &Path) -> Result<Self> {
        let file = open_lock(path)?;
        file.try_lock_exclusive()?;
        Ok(Self(file))
    }
}
impl Drop for BusLock {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.0);
    }
}
