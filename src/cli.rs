use crate::{
    autostart,
    config::{self, Binding, Chord, Config},
    monitor::{self, Monitor, Timings},
    platform,
    protocol::{self, Unsupported},
    storage,
};
use anyhow::{ensure, Result};
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde_json::{json, Value};
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(
    name = "dellctl",
    version,
    about = "Direct Dell monitor control for macOS and Windows"
)]
pub struct Cli {
    #[arg(long, global = true, help = "Override hotkey configuration path")]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}
#[derive(Args, Debug)]
struct Target {
    #[arg(
        long,
        help = "Model, serial, or MODEL:SERIAL; required if multiple displays match"
    )]
    monitor: Option<String>,
}
#[derive(Args, Debug)]
struct Query {
    #[arg(long)]
    json: bool,
    #[arg(long)]
    timings: bool,
}
#[derive(Args, Debug)]
struct Adjustment {
    #[arg(value_enum)]
    feature: Level,
    #[arg(default_value_t = 5, value_parser = clap::value_parser!(u8).range(1..=100))]
    step: u8,
    #[command(flatten)]
    target: Target,
}
#[derive(ValueEnum, Clone, Copy, Debug)]
enum Level {
    Brightness,
    Contrast,
}
impl Level {
    fn name(self) -> &'static str {
        match self {
            Self::Brightness => "brightness",
            Self::Contrast => "contrast",
        }
    }
    fn code(self) -> u8 {
        match self {
            Self::Brightness => 0x10,
            Self::Contrast => 0x12,
        }
    }
}
#[derive(Subcommand, Debug)]
enum Setting {
    Brightness {
        #[arg(value_parser = clap::value_parser!(u8).range(0..=100))]
        value: u8,
    },
    Contrast {
        #[arg(value_parser = clap::value_parser!(u8).range(0..=100))]
        value: u8,
    },
    AutoBrightness {
        #[arg(value_enum)]
        value: Switch,
    },
}
#[derive(ValueEnum, Clone, Copy, Debug)]
enum Switch {
    On,
    Off,
}
#[derive(Subcommand, Debug)]
enum Command {
    List {
        #[command(flatten)]
        query: Query,
        #[arg(long, conflicts_with = "refresh")]
        brief: bool,
        #[arg(long)]
        refresh: bool,
    },
    Status {
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        query: Query,
        #[arg(long)]
        refresh: bool,
    },
    Inputs {
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        query: Query,
    },
    Capabilities {
        #[command(flatten)]
        target: Target,
    },
    Set {
        #[arg(long, global = true)]
        monitor: Option<String>,
        #[command(subcommand)]
        setting: Setting,
    },
    #[command(visible_alias = "inc")]
    Increase(Adjustment),
    #[command(visible_alias = "dec")]
    Decrease(Adjustment),
    Input {
        #[arg(value_parser = protocol::input_value)]
        name: u16,
        #[command(flatten)]
        target: Target,
        #[arg(long)]
        dry_run: bool,
    },
    Doctor,
    Hotkeys {
        #[command(subcommand)]
        command: Hotkeys,
    },
}
#[derive(Subcommand, Debug)]
enum Hotkeys {
    Bind {
        #[arg(long)]
        key: String,
        #[arg(long)]
        monitor: String,
        #[arg(long, required_unless_present = "cycle", conflicts_with = "cycle")]
        input: Option<String>,
        #[arg(
            long,
            value_delimiter = ',',
            num_args = 1,
            required_unless_present = "input"
        )]
        cycle: Option<Vec<String>>,
    },
    Unbind {
        #[arg(long)]
        key: String,
    },
    List {
        #[arg(long)]
        json: bool,
    },
    Check,
    Run {
        #[arg(long)]
        log_file: Option<PathBuf>,
    },
    Install,
    Uninstall,
}
fn print_json(value: &impl serde::Serialize) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}
fn reading(code: u8, result: Result<protocol::VcpValue>) -> Value {
    match result {
        Ok(v) => {
            let mut out = json!({"state":"ok","current":v.current,"maximum":v.maximum});
            if code == 0x66 {
                match protocol::auto_state(v.current) {
                    Some(enabled) => out["enabled"] = json!(enabled),
                    None => out["state"] = json!("unknown"),
                }
            } else if code == 0x60 {
                out["name"] = json!(protocol::input_name(v.current & 255));
            }
            out
        }
        Err(e) if e.is::<Unsupported>() => json!({"state":"unsupported"}),
        Err(e) => json!({"state":"error","error":format!("{e:#}")}),
    }
}
fn status(monitor: &mut Monitor, refresh: bool, timings: &Timings) -> Value {
    let mut out = serde_json::to_value(&monitor.identity).expect("serializable identity");
    let id = monitor.identity.id.clone();
    let mut read =
        |name: &str, code| timings.measure(&format!("{id} {name}"), || monitor.read(code));
    let brightness = read("brightness", 0x10);
    let contrast = read("contrast", 0x12);
    let input = read("input", 0x60);
    let capabilities = timings.measure(&format!("{id} capabilities"), || {
        monitor.status_capabilities(refresh)
    });
    #[cfg(windows)]
    if [&brightness, &contrast, &input]
        .iter()
        .all(|r| r.as_ref().is_err_and(platform::i2c_failure))
        && (capabilities.as_ref().is_err_and(platform::i2c_failure)
            || matches!(&capabilities, Ok((_, "cache"))))
        && platform::mst_connection(&monitor.context)
    {
        for field in ["brightness", "contrast", "input", "autoBrightness"] {
            out[field] = json!({"state":"unsupported","reason":"mst"});
        }
        return out;
    }
    out["brightness"] = reading(0x10, brightness);
    out["contrast"] = reading(0x12, contrast);
    out["input"] = reading(0x60, input);
    let supported = match capabilities {
        Ok((caps, source)) => {
            out["capabilitiesSource"] = json!(source);
            Some(caps.auto_brightness(&monitor.identity.model))
        }
        Err(e) => {
            out["capabilityError"] = json!(format!("{e:#}"));
            None
        }
    };
    out["autoBrightness"] = timings.measure(&format!("{id} auto-brightness"), || {
        if supported == Some(false) {
            json!({"state":"unsupported"})
        } else {
            reading(0x66, monitor.read(0x66))
        }
    });
    out
}
fn display_reading(v: &Value) -> String {
    if v["state"] != "ok" {
        return format!(
            "{}{}",
            v["state"].as_str().unwrap_or("unknown"),
            v["error"]
                .as_str()
                .map(|e| format!(": {e}"))
                .unwrap_or_default()
        );
    }
    if let Some(enabled) = v["enabled"].as_bool() {
        return if enabled { "on" } else { "off" }.into();
    }
    if let Some(name) = v["name"].as_str() {
        return name.into();
    }
    format!("{}/{}", v["current"], v["maximum"])
}
fn common_status_error(v: &Value) -> Option<&str> {
    let error = v["capabilityError"].as_str()?;
    ["brightness", "contrast", "autoBrightness", "input"]
        .iter()
        .all(|&key| v[key]["state"] == "error" && v[key]["error"].as_str() == Some(error))
        .then_some(error)
}
fn print_statuses(values: Vec<Value>, json: bool) -> Result<()> {
    if json {
        return print_json(&values);
    }
    if values.is_empty() {
        println!("No connected Dell monitors found.");
    }
    for v in values {
        if v["brightness"]["reason"] == "mst" {
            println!(
                "{}\n  MST 串联显示器不支持独立 DDC/CI 控制",
                v["id"].as_str().unwrap_or_default()
            );
            continue;
        }
        if let Some(error) = common_status_error(&v) {
            println!(
                "{}\n  Status unavailable: {error}",
                v["id"].as_str().unwrap_or_default()
            );
            continue;
        }
        println!(
            "{}\n  brightness {}  contrast {}  auto-brightness {}  input {}",
            v["id"].as_str().unwrap_or_default(),
            display_reading(&v["brightness"]),
            display_reading(&v["contrast"]),
            display_reading(&v["autoBrightness"]),
            display_reading(&v["input"])
        );
        if let Some(e) = v["capabilityError"].as_str() {
            println!("  capabilities: {e}");
        }
    }
    Ok(())
}
fn hotkeys(command: Hotkeys) -> Result<()> {
    match command {
        Hotkeys::Run { log_file } => return config::run(false, log_file.as_deref()),
        Hotkeys::Check => return config::run(true, None),
        Hotkeys::Install => return autostart::install(),
        Hotkeys::Uninstall => return autostart::uninstall(),
        _ => {}
    }
    let mut config = Config::load()?;
    match command {
        Hotkeys::List { json } => {
            if json {
                print_json(&config)?;
            } else {
                for b in config.bindings {
                    println!("{}  {}  {}", b.key, b.monitor, b.inputs.join(" -> "));
                }
            }
        }
        Hotkeys::Unbind { key } => {
            let key = Chord::parse(&key)?.normalized;
            let old = config.bindings.len();
            config.bindings.retain(|b| b.key != key);
            ensure!(old != config.bindings.len(), "No binding for {key}");
            config.save()?;
            println!("Removed {key}. Restart the hotkey runner to apply.");
        }
        Hotkeys::Bind {
            key,
            monitor,
            input,
            cycle,
        } => {
            let mut binding = Binding::new(
                &key,
                monitor.clone(),
                cycle.unwrap_or_else(|| vec![input.expect("clap requires input or cycle")]),
            )?;
            let _lock = storage::BusLock::acquire()?;
            let mut monitors = platform::enumerate()?;
            let monitor = monitor::select(&mut monitors, Some(&monitor))?;
            let caps = monitor.capabilities()?;
            for name in &binding.inputs {
                caps.input(protocol::input_value(name)?)?;
            }
            binding.monitor = monitor.identity.id.clone();
            config.bindings.retain(|b| b.key != binding.key);
            config.bindings.push(binding);
            config.save()?;
            println!("Binding saved. Restart the hotkey runner to apply.");
        }
        _ => unreachable!(),
    }
    Ok(())
}
pub fn run(cli: Cli) -> Result<()> {
    if let Some(path) = cli.config {
        std::env::set_var("DELLCTL_CONFIG", path);
    }
    if let Command::Hotkeys { command } = cli.command {
        return hotkeys(command);
    }
    let timings = Timings::new(match &cli.command {
        Command::List { query, .. }
        | Command::Status { query, .. }
        | Command::Inputs { query, .. } => query.timings,
        _ => false,
    });
    let _lock = timings.measure("lock", storage::BusLock::acquire)?;
    let mut monitors = timings.measure("enumeration", platform::enumerate)?;
    match cli.command {
        Command::List {
            query,
            brief,
            refresh,
        } => {
            if brief {
                if query.json {
                    print_json(&monitors.iter().map(|m| &m.identity).collect::<Vec<_>>())?;
                } else {
                    for m in monitors {
                        println!("{}", m.identity.id);
                    }
                }
            } else {
                let values = monitors
                    .iter_mut()
                    .map(|m| status(m, refresh, &timings))
                    .collect();
                print_statuses(values, query.json)?;
            }
        }
        Command::Status {
            target,
            query,
            refresh,
        } => {
            let m = monitor::select(&mut monitors, target.monitor.as_deref())?;
            print_statuses(vec![status(m, refresh, &timings)], query.json)?;
        }
        Command::Inputs { target, query } => {
            let m = monitor::select(&mut monitors, target.monitor.as_deref())?;
            let caps = m.capabilities()?;
            let current = m.read(0x60)?.current & 255;
            let values = caps.features.get(&0x60).cloned().unwrap_or_default();
            if query.json {
                print_json(&values.iter().map(|v| json!({"name":protocol::input_name(*v),"code":v,"active":*v==current})).collect::<Vec<_>>())?;
            } else {
                for v in values {
                    println!(
                        "{} {}  0x{v:02X}",
                        if v == current { "*" } else { " " },
                        protocol::input_name(v)
                    );
                }
            }
        }
        Command::Capabilities { target } => {
            println!(
                "{}",
                monitor::select(&mut monitors, target.monitor.as_deref())?
                    .transport
                    .capabilities()?
            );
        }
        Command::Set {
            monitor: target,
            setting,
        } => {
            let m = monitor::select(&mut monitors, target.as_deref())?;
            match setting {
                Setting::Brightness { value } | Setting::Contrast { value } => {
                    let feature = if matches!(setting, Setting::Brightness { .. }) {
                        Level::Brightness
                    } else {
                        Level::Contrast
                    };
                    let result = m.level(feature.code(), Some(value), None)?;
                    println!(
                        "{} {} {}/{} (verified)",
                        m.identity.id,
                        feature.name(),
                        result.current,
                        result.maximum
                    );
                }
                Setting::AutoBrightness { value } => {
                    let enabled = matches!(value, Switch::On);
                    let result = m.auto_brightness(enabled)?;
                    println!(
                        "{} auto-brightness {} (verified, raw 0x{:02X})",
                        m.identity.id,
                        if enabled { "on" } else { "off" },
                        result.current
                    );
                }
            }
        }
        Command::Increase(ref adjustment) | Command::Decrease(ref adjustment) => {
            let delta = adjustment.step as i16
                * if matches!(cli.command, Command::Decrease(_)) {
                    -1
                } else {
                    1
                };
            let m = monitor::select(&mut monitors, adjustment.target.monitor.as_deref())?;
            let result = m.level(adjustment.feature.code(), None, Some(delta))?;
            println!(
                "{} {} {delta:+}pp -> {}/{} (verified)",
                m.identity.id,
                adjustment.feature.name(),
                result.current,
                result.maximum
            );
        }
        Command::Input {
            name,
            target,
            dry_run,
        } => {
            let m = monitor::select(&mut monitors, target.monitor.as_deref())?;
            if dry_run {
                m.capabilities()?.input(name)?;
                println!("Would send VCP 0x60 = 0x{name:02X} to {}.", m.identity.id);
            } else {
                m.input(name)?;
                println!(
                    "{} input {} (sent; switching away may prevent readback)",
                    m.identity.id,
                    protocol::input_name(name)
                );
            }
        }
        Command::Doctor => {
            println!("Backend: {}\nDell monitors: {}\nConfig: {}\nCache: {}\nDDC/CI must be enabled in monitor OSD. Quit competing control apps if reads are unstable.",
                platform::backend_name(), monitors.len(), storage::config_path()?.display(), storage::cache_dir()?.display());
            ensure!(
                !monitors.is_empty(),
                "No reachable Dell monitors; check backend, cable, driver and topology"
            );
        }
        Command::Hotkeys { .. } => unreachable!(),
    }
    Ok(())
}

#[cfg(test)]
mod status_tests {
    use super::*;

    #[test]
    fn only_collapse_identical_failures() {
        let mut v = json!({"capabilityError": "I2C"});
        for key in ["brightness", "contrast", "autoBrightness", "input"] {
            v[key] = json!({"state":"error","error":"I2C"});
        }
        assert_eq!(common_status_error(&v), Some("I2C"));
        v["input"]["error"] = json!("timeout");
        assert_eq!(common_status_error(&v), None);
        v["input"] = json!({"state":"ok","name":"dp1"});
        assert_eq!(common_status_error(&v), None);
    }
}
