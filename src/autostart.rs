use crate::{config::Config, storage};
use anyhow::{ensure, Context, Result};
use std::{fs, path::PathBuf, process::Command};

fn executable() -> Result<String> {
    std::env::current_exe()?
        .canonicalize()?
        .into_os_string()
        .into_string()
        .map_err(|_| anyhow::anyhow!("Executable path must be valid Unicode"))
}
fn run(command: &mut Command) -> Result<()> {
    let output = command.output().context("Cannot run service manager")?;
    ensure!(
        output.status.success(),
        "Service manager failed ({}): {}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}
fn check_config() -> Result<()> {
    ensure!(
        !Config::load()?.bindings.is_empty(),
        "Create a hotkey binding before installing"
    );
    Ok(())
}
pub fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
pub fn windows_quote(s: &str) -> String {
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in s.chars() {
        if c == '\\' {
            slashes += 1;
            continue;
        }
        out.extend(std::iter::repeat_n(
            '\\',
            if c == '"' { slashes * 2 + 1 } else { slashes },
        ));
        slashes = 0;
        out.push(c);
    }
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}
pub fn windows_normal_path(path: &str) -> String {
    if let Some(path) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{path}")
    } else {
        path.strip_prefix(r"\\?\").unwrap_or(path).to_owned()
    }
}

#[cfg(target_os = "macos")]
const LABEL: &str = "local.dellctl.hotkeys";
#[cfg(target_os = "macos")]
fn agent_path() -> Result<PathBuf> {
    Ok(dirs::home_dir()
        .context("Missing home directory")?
        .join(format!("Library/LaunchAgents/{LABEL}.plist")))
}
#[cfg(target_os = "macos")]
fn stop_agent() -> Result<()> {
    let service = format!("gui/{}/{LABEL}", unsafe { libc::getuid() });
    if Command::new("/bin/launchctl")
        .args(["print", &service])
        .output()?
        .status
        .success()
    {
        run(Command::new("/bin/launchctl").args(["bootout", &service]))?;
    }
    Ok(())
}
#[cfg(target_os = "macos")]
pub fn install() -> Result<()> {
    check_config()?;
    let path = agent_path()?;
    if path.exists() {
        let old = plist::Value::from_file(&path)?;
        ensure!(
            old.as_dictionary()
                .and_then(|d| d.get("Label"))
                .and_then(|v| v.as_string())
                == Some(LABEL),
            "Refusing to replace unrelated LaunchAgent"
        );
    }
    let logs = dirs::home_dir()
        .context("Missing home directory")?
        .join("Library/Logs/dellctl/hotkeys.log");
    fs::create_dir_all(logs.parent().unwrap())?;
    let value = serde_json::json!({
        "Label":LABEL, "ProgramArguments":[executable()?,"--config",storage::config_path()?,"hotkeys","run"],
        "RunAtLoad":true, "KeepAlive":{"SuccessfulExit":false}, "ThrottleInterval":10,
        "LimitLoadToSessionType":"Aqua", "StandardOutPath":logs, "StandardErrorPath":logs
    });
    let mut bytes = vec![];
    plist::to_writer_xml(&mut bytes, &value)?;
    stop_agent()?;
    storage::atomic_write(&path, &bytes)?;
    run(Command::new("/bin/launchctl")
        .args(["bootstrap", &format!("gui/{}", unsafe { libc::getuid() })])
        .arg(&path))?;
    println!("Installed {}. Log: {}", path.display(), logs.display());
    Ok(())
}
#[cfg(target_os = "macos")]
pub fn uninstall() -> Result<()> {
    stop_agent()?;
    let path = agent_path()?;
    if path.exists() {
        fs::remove_file(path)?;
    }
    println!("Hotkey agent removed; bindings retained.");
    Ok(())
}

pub fn task_xml(user: &str, exe: &str, config: &str, log: &str) -> String {
    let args = format!(
        "--config {} hotkeys run --log-file {}",
        windows_quote(config),
        windows_quote(log)
    );
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
<RegistrationInfo><Description>dellctl managed hotkeys v1</Description></RegistrationInfo>
<Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId></LogonTrigger></Triggers>
<Principals><Principal id="CurrentUser"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><ExecutionTimeLimit>PT0S</ExecutionTimeLimit><RestartOnFailure><Interval>PT1M</Interval><Count>3</Count></RestartOnFailure></Settings>
<Actions Context="CurrentUser"><Exec><Command>{exe}</Command><Arguments>{args}</Arguments></Exec></Actions>
</Task>"#,
        user = xml_escape(user),
        exe = xml_escape(exe),
        args = xml_escape(&args)
    )
}
#[cfg(windows)]
fn user() -> Result<String> {
    use windows_sys::Win32::Security::Authentication::Identity::{
        GetUserNameExW, NameSamCompatible,
    };
    let mut size = 0;
    unsafe {
        GetUserNameExW(NameSamCompatible, std::ptr::null_mut(), &mut size);
    }
    ensure!(
        size > 0 && size < 32768,
        "Cannot resolve current Windows user"
    );
    let mut bytes = vec![0u16; size as usize];
    ensure!(
        unsafe { GetUserNameExW(NameSamCompatible, bytes.as_mut_ptr(), &mut size) },
        "Cannot resolve current Windows user"
    );
    Ok(String::from_utf16(&bytes[..size as usize])?)
}
#[cfg(windows)]
fn task_name(user: &str) -> String {
    format!(
        "dellctl-hotkeys-{}",
        &crate::cache::digest(user.to_lowercase().as_bytes())[..16]
    )
}
#[cfg(windows)]
fn scheduler() -> Result<Command> {
    let root = std::env::var_os("SystemRoot").context("Missing SystemRoot")?;
    Ok(Command::new(
        PathBuf::from(root).join("System32/schtasks.exe"),
    ))
}
#[cfg(windows)]
fn owned_task(name: &str) -> Result<bool> {
    let output = scheduler()?
        .args(["/Query", "/TN", name, "/XML"])
        .output()?;
    if !output.status.success() {
        // Validate that the scheduler itself is accessible before treating this as absent.
        run(scheduler()?.arg("/Query"))?;
        return Ok(false);
    }
    // schtasks output can be UTF-16LE when redirected, depending on Windows version.
    let text = if output.stdout.starts_with(&[0xff, 0xfe]) || output.stdout.get(1) == Some(&0) {
        let data = output
            .stdout
            .strip_prefix(&[0xff, 0xfe])
            .unwrap_or(&output.stdout);
        String::from_utf16(
            &data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .collect::<Vec<_>>(),
        )?
    } else {
        String::from_utf8(output.stdout)?
    };
    let doc = roxmltree::Document::parse(text.trim_start_matches('\u{feff}'))?;
    ensure!(
        doc.descendants().any(
            |n| n.has_tag_name("Description") && n.text() == Some("dellctl managed hotkeys v1")
        ),
        "Refusing to replace/remove an unrelated scheduled task"
    );
    Ok(true)
}
#[cfg(windows)]
pub fn install() -> Result<()> {
    check_config()?;
    let user = user()?;
    let name = task_name(&user);
    let exists = owned_task(&name)?;
    let logs = storage::cache_dir()?.join("logs/hotkeys.log");
    fs::create_dir_all(logs.parent().unwrap())?;
    let config = storage::config_path()?;
    // Strip verbatim prefix introduced by canonicalize; Task Scheduler expects a normal path.
    let exe = executable()?;
    let exe = windows_normal_path(&exe);
    let xml = task_xml(
        &user,
        &exe,
        config.to_str().context("Non-Unicode config path")?,
        logs.to_str().context("Non-Unicode log path")?,
    );
    let temporary = tempfile::tempdir()?;
    let path = temporary.path().join("task.xml");
    // schtasks imports XML as a Windows wide string. Include the UTF-16LE BOM.
    let bytes: Vec<u8> = std::iter::once(0xfeff)
        .chain(xml.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    storage::atomic_write(&path, &bytes)?;
    if exists {
        run(scheduler()?.args(["/End", "/TN", &name]))?;
    }
    let mut create = scheduler()?;
    create.args(["/Create", "/TN", &name, "/XML"]).arg(path);
    // Never force replacement unless the existing task's ownership was verified.
    if exists {
        create.arg("/F");
    }
    run(&mut create)?;
    run(scheduler()?.args(["/Run", "/TN", &name]))?;
    println!("Installed scheduled task {name}. Log: {}", logs.display());
    Ok(())
}
#[cfg(windows)]
pub fn uninstall() -> Result<()> {
    let name = task_name(&user()?);
    if owned_task(&name)? {
        run(scheduler()?.args(["/End", "/TN", &name]))?;
        run(scheduler()?.args(["/Delete", "/TN", &name, "/F"]))?;
    }
    println!("Hotkey task removed; bindings retained.");
    Ok(())
}
