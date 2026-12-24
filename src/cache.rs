use crate::{protocol::Capabilities, storage};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CacheContext {
    pub edid_digest: String,
    pub connection: String,
    pub boot_session: String,
}
#[derive(Serialize, Deserialize)]
struct Entry {
    version: u8,
    context: CacheContext,
    stored_at: u64,
    text: String,
}
pub struct CapabilityCache {
    directory: PathBuf,
}
impl CapabilityCache {
    pub fn new() -> Result<Self> {
        Ok(Self::at(storage::cache_dir()?.join("capabilities-rust")))
    }
    pub fn at(directory: PathBuf) -> Self {
        Self { directory }
    }
    pub fn file(&self, context: &CacheContext) -> PathBuf {
        self.directory
            .join(format!("{}.json", digest(context.edid_digest.as_bytes())))
    }
    pub fn load(&self, context: &CacheContext, now: u64) -> Option<String> {
        if context.boot_session.is_empty() {
            return None;
        }
        let file = self.file(context);
        if fs::metadata(&file).ok()?.len() > 32768 {
            return None;
        }
        let entry: Entry = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
        if entry.version != 1
            || entry.context != *context
            || now < entry.stored_at
            || now - entry.stored_at >= 86400
            || Capabilities::parse(&entry.text).is_err()
        {
            return None;
        }
        Some(entry.text)
    }
    pub fn store(&self, context: &CacheContext, text: &str, now: u64) -> Result<()> {
        if context.boot_session.is_empty() {
            return Ok(());
        }
        Capabilities::parse(text)?;
        let entry = Entry {
            version: 1,
            context: context.clone(),
            stored_at: now,
            text: text.to_owned(),
        };
        storage::atomic_write(&self.file(context), &serde_json::to_vec(&entry)?)
    }
    pub fn invalidate(&self, context: &CacheContext) {
        let _ = fs::remove_file(self.file(context));
    }
    pub fn directory(&self) -> &Path {
        &self.directory
    }
}
