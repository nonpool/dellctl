use crate::{
    cache::{self, CacheContext, CapabilityCache},
    protocol::{self, Capabilities, Identity, Unsupported, VcpValue},
};
use anyhow::{bail, ensure, Result};
use std::time::Instant;

pub trait Transport {
    fn read(&mut self, code: u8) -> Result<VcpValue>;
    fn write(&mut self, code: u8, value: u16) -> Result<()>;
    fn capabilities(&mut self) -> Result<String>;
}
pub struct Monitor {
    pub identity: Identity,
    pub context: CacheContext,
    pub transport: Box<dyn Transport>,
}
impl Monitor {
    pub fn read(&mut self, code: u8) -> Result<VcpValue> {
        self.transport.read(code)
    }
    pub fn capabilities(&mut self) -> Result<Capabilities> {
        Capabilities::parse(&self.transport.capabilities()?)
    }
    pub fn status_capabilities(&mut self, refresh: bool) -> Result<(Capabilities, &'static str)> {
        let cache = CapabilityCache::new().ok();
        if let Some(cache) = &cache {
            if refresh {
                cache.invalidate(&self.context);
            } else if let Some(text) = cache.load(&self.context, cache::now()) {
                return Ok((Capabilities::parse(&text)?, "cache"));
            }
        }
        let text = self.transport.capabilities()?;
        let caps = Capabilities::parse(&text)?;
        if let Some(cache) = cache {
            let _ = cache.store(&self.context, &text, cache::now());
        }
        Ok((caps, "display"))
    }
    fn verify_write(&mut self, code: u8, value: u16, old: u16) -> Result<VcpValue> {
        self.transport.write(code, value)?;
        let actual = self.read(code)?;
        ensure!(actual.current == value, "Write not verified: previous {old}, requested {value}, read {}. Check auto brightness, HDR, presets or another controller", actual.current);
        Ok(actual)
    }
    pub fn level(&mut self, code: u8, percent: Option<u8>, delta: Option<i16>) -> Result<VcpValue> {
        ensure!(
            [0x10, 0x12].contains(&code),
            "Not a brightness/contrast code"
        );
        ensure!(
            percent.is_some() != delta.is_some(),
            "Specify absolute OR relative level"
        );
        if let Some(p) = percent {
            ensure!(p <= 100, "Level must be 0...100");
        }
        if let Some(d) = delta {
            ensure!((-100..=100).contains(&d) && d != 0, "Invalid step");
        }
        let old = self.read(code)?;
        let target = match percent {
            Some(p) => protocol::absolute(p, old.maximum)?,
            None => protocol::relative(old, delta.expect("validated delta"))?,
        };
        if target == old.current {
            return Ok(old);
        }
        self.verify_write(code, target, old.current)
    }
    pub fn auto_brightness(&mut self, enabled: bool) -> Result<VcpValue> {
        let caps = self.capabilities()?;
        if !caps.auto_brightness(&self.identity.model) {
            return Err(Unsupported(0x66).into());
        }
        let old = self.read(0x66)?;
        ensure!(
            protocol::auto_state(old.current).is_some(),
            "Unknown auto-brightness bit state; refusing to write"
        );
        self.verify_write(
            0x66,
            protocol::auto_value(old.current, enabled),
            old.current,
        )
    }
    pub fn input(&mut self, value: u16) -> Result<()> {
        self.capabilities()?.input(value)?;
        self.transport.write(0x60, value)
    }
}
pub fn select<'a>(monitors: &'a mut [Monitor], selector: Option<&str>) -> Result<&'a mut Monitor> {
    let matches: Vec<_> = monitors
        .iter()
        .enumerate()
        .filter(|(_, m)| {
            selector.is_none_or(|s| {
                m.identity.id == s
                    || m.identity.model == s
                    || m.identity.serial == s
                    || m.identity.model.trim_start_matches("DELL ") == s
            })
        })
        .map(|(i, _)| i)
        .collect();
    match matches.as_slice() {
        [index] => Ok(&mut monitors[*index]),
        [] => bail!("No matching connected Dell monitor"),
        _ => bail!("Multiple monitors match; use --monitor MODEL:SERIAL"),
    }
}
pub struct Timings {
    enabled: bool,
    start: Instant,
}
impl Timings {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            start: Instant::now(),
        }
    }
    pub fn measure<T>(&self, name: &str, f: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        let value = f();
        if self.enabled {
            eprintln!("timing {name}: {:.3} s", start.elapsed().as_secs_f64());
        }
        value
    }
}
impl Drop for Timings {
    fn drop(&mut self) {
        if self.enabled {
            eprintln!("timing total: {:.3} s", self.start.elapsed().as_secs_f64());
        }
    }
}
