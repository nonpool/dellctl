use crate::{monitor, platform, protocol, storage};
use anyhow::{ensure, Context, Result};
use global_hotkey::{
    hotkey::{Code, HotKey, Modifiers},
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
    sync::{mpsc, Arc, Mutex},
    thread,
};

#[derive(Debug)]
pub struct Chord {
    pub normalized: String,
    pub hotkey: HotKey,
}
impl Chord {
    pub fn parse(text: &str) -> Result<Self> {
        let lower = text.to_ascii_lowercase();
        let parts: Vec<_> = lower.split('+').collect();
        ensure!(parts.len() >= 2, "Use a chord such as ctrl+alt+cmd+1");
        let mut modifiers = Modifiers::empty();
        let mut names = HashSet::new();
        for part in &parts[..parts.len() - 1] {
            let (name, modifier) = match *part {
                "ctrl" => ("ctrl", Modifiers::CONTROL),
                "alt" => ("alt", Modifiers::ALT),
                "shift" => ("shift", Modifiers::SHIFT),
                "cmd" | "win" => ("cmd", Modifiers::META),
                _ => anyhow::bail!("Invalid modifier '{part}'"),
            };
            ensure!(names.insert(name), "Repeated modifier '{part}'");
            modifiers |= modifier;
        }
        ensure!(
            names.iter().any(|n| *n != "shift"),
            "Use ctrl, alt or cmd/win, not shift alone"
        );
        let key = parts[parts.len() - 1];
        let code_name = match key {
            "return" => "Enter",
            "tab" => "Tab",
            "space" => "Space",
            "escape" => "Escape",
            "left" => "ArrowLeft",
            "right" => "ArrowRight",
            "down" => "ArrowDown",
            "up" => "ArrowUp",
            "=" => "Equal",
            "-" => "Minus",
            "[" => "BracketLeft",
            "]" => "BracketRight",
            "'" => "Quote",
            ";" => "Semicolon",
            "\\" => "Backslash",
            "," => "Comma",
            "/" => "Slash",
            "." => "Period",
            _ => "",
        };
        let code_string = if !code_name.is_empty() {
            code_name.to_string()
        } else if key.len() == 1 && key.as_bytes()[0].is_ascii_lowercase() {
            format!("Key{}", key.to_ascii_uppercase())
        } else if key.len() == 1 && key.as_bytes()[0].is_ascii_digit() {
            format!("Digit{key}")
        } else if let Some(digit) = key
            .strip_prefix("numpad")
            .filter(|s| s.len() == 1 && s.as_bytes()[0].is_ascii_digit())
        {
            format!("Numpad{digit}")
        } else if key
            .strip_prefix('f')
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| (1..=12).contains(&n))
        {
            key.to_ascii_uppercase()
        } else {
            anyhow::bail!("Unsupported hotkey key '{key}'");
        };
        let code = code_string
            .parse::<Code>()
            .map_err(|_| anyhow::anyhow!("Unknown key '{key}'"))?;
        let mut normalized: Vec<_> = ["ctrl", "alt", "shift", "cmd"]
            .into_iter()
            .filter(|n| names.contains(n))
            .collect();
        normalized.push(key);
        Ok(Self {
            normalized: normalized.join("+"),
            hotkey: HotKey::new(Some(modifiers), code),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Binding {
    pub key: String,
    pub monitor: String,
    pub inputs: Vec<String>,
}
impl Binding {
    pub fn new(key: &str, monitor: String, inputs: Vec<String>) -> Result<Self> {
        ensure!(
            !monitor.trim().is_empty() && !inputs.is_empty(),
            "Binding requires a monitor and inputs"
        );
        let values = inputs
            .iter()
            .map(|v| protocol::input_value(v))
            .collect::<Result<Vec<_>>>()?;
        ensure!(
            values.iter().copied().collect::<HashSet<_>>().len() == values.len(),
            "Repeated inputs in cycle"
        );
        Ok(Self {
            key: Chord::parse(key)?.normalized,
            monitor,
            inputs: values.into_iter().map(protocol::input_name).collect(),
        })
    }
    pub fn next(&self, current: u16) -> Result<u16> {
        let values = self
            .inputs
            .iter()
            .map(|v| protocol::input_value(v))
            .collect::<Result<Vec<_>>>()?;
        ensure!(!values.is_empty(), "Empty input cycle");
        let index = values
            .iter()
            .position(|v| *v == current & 255)
            .map(|i| (i + 1) % values.len())
            .unwrap_or(0);
        Ok(values[index])
    }
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Config {
    pub version: u8,
    pub bindings: Vec<Binding>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            version: 1,
            bindings: vec![],
        }
    }
}
impl Config {
    pub fn load() -> Result<Self> {
        Self::from_path(&storage::config_path()?)
    }
    pub fn from_path(path: &Path) -> Result<Self> {
        let mut file = match File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.into()),
        };
        ensure!(
            file.metadata()?.len() <= 1024 * 1024,
            "Hotkey config too large"
        );
        let mut bytes = vec![];
        file.read_to_end(&mut bytes)?;
        let mut config: Self = serde_json::from_slice(&bytes)?;
        ensure!(config.version == 1, "Unsupported hotkey config version");
        let mut keys = HashSet::new();
        for binding in &mut config.bindings {
            *binding = Binding::new(
                &binding.key,
                binding.monitor.clone(),
                binding.inputs.clone(),
            )?;
            ensure!(
                keys.insert(binding.key.clone()),
                "Duplicate hotkey {}",
                binding.key
            );
        }
        Ok(config)
    }
    pub fn save(&self) -> Result<()> {
        storage::atomic_write(&storage::config_path()?, &serde_json::to_vec_pretty(self)?)
    }
}

fn log(file: &Option<Arc<Mutex<File>>>, text: &str) {
    eprintln!("{text}");
    if let Some(file) = file {
        if let Ok(mut file) = file.lock() {
            let _ = writeln!(file, "{} {text}", crate::cache::now());
        }
    }
}
pub fn run(check: bool, log_path: Option<&Path>) -> Result<()> {
    let logfile = if let Some(path) = log_path {
        fs::create_dir_all(path.parent().context("Log path has no parent")?)?;
        Some(Arc::new(Mutex::new(
            OpenOptions::new().create(true).append(true).open(path)?,
        )))
    } else {
        None
    };
    let result = listen(check, logfile.clone());
    if let Err(e) = &result {
        if logfile.is_some() {
            log(&logfile, &format!("Hotkey listener failed: {e:#}"));
        }
    }
    result
}
fn listen(check: bool, logfile: Option<Arc<Mutex<File>>>) -> Result<()> {
    let path = storage::config_path()?;
    let config = Config::from_path(&path)?;
    ensure!(
        !config.bindings.is_empty(),
        "No bindings in {}; use hotkeys bind first",
        path.display()
    );
    let _runner = storage::BusLock::try_at(&storage::cache_dir()?.join("hotkeys.lock"))
        .context("Cannot lock hotkey runner; stop another dellctl hotkeys run before run/check")?;
    // A scheduled listener owns its console. Keep interactive shells attached.
    #[cfg(windows)]
    if logfile.is_some() {
        use windows_sys::Win32::System::Console::{FreeConsole, GetConsoleProcessList};
        let mut pid = 0;
        unsafe {
            if GetConsoleProcessList(&mut pid, 1) == 1 && pid == std::process::id() {
                FreeConsole();
            }
        }
    }
    platform::prepare_event_loop();
    let manager = GlobalHotKeyManager::new().context("Cannot initialize global hotkeys")?;
    let keys: Vec<_> = config
        .bindings
        .iter()
        .map(|b| Chord::parse(&b.key).map(|c| c.hotkey))
        .collect::<Result<_>>()?;
    for key in &keys {
        #[cfg(windows)]
        ensure!(key.key != Code::F12, "Windows reserves F12 for debuggers");
        manager
            .register(*key)
            .with_context(|| format!("Cannot register hotkey {}; it may be in use", key.id()))?;
    }
    if check {
        manager.unregister_all(&keys)?;
        println!(
            "Registered {} hotkeys successfully; released on exit.",
            keys.len()
        );
        return Ok(());
    }
    let (sender, receiver) = mpsc::sync_channel::<usize>(0);
    GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
        if event.state == HotKeyState::Pressed {
            if let Some(index) = keys.iter().position(|key| key.id() == event.id) {
                let _ = sender.try_send(index);
            }
        }
    }));
    log(
        &logfile,
        &format!(
            "Listening for {} hotkeys. Ctrl-C to stop.",
            config.bindings.len()
        ),
    );
    thread::spawn(move || {
        for index in receiver {
            let binding = &config.bindings[index];
            let result = (|| -> Result<String> {
                let _lock = storage::BusLock::acquire()?;
                let mut monitors = platform::enumerate()?;
                let monitor = monitor::select(&mut monitors, Some(&binding.monitor))?;
                let current = if binding.inputs.len() > 1 {
                    monitor.read(0x60)?.current
                } else {
                    0
                };
                let next = binding.next(current)?;
                monitor.input(next)?;
                Ok(format!(
                    "{}: {} -> {} (sent)",
                    binding.key,
                    monitor.identity.id,
                    protocol::input_name(next)
                ))
            })();
            match result {
                Ok(message) => log(&logfile, &message),
                Err(e) => log(&logfile, &format!("{}: {e:#}", binding.key)),
            }
        }
    });
    let result = platform::run_event_loop();
    drop(manager);
    result
}
