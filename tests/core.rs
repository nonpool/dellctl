use anyhow::{bail, Result};
use clap::Parser;
use dellctl::{
    autostart::{task_xml, windows_normal_path, windows_quote},
    cache::{CacheContext, CapabilityCache},
    cli::Cli,
    config::{Binding, Chord, Config},
    monitor::{select, Monitor, Transport},
    platform::require_unambiguous,
    protocol::{self, Capabilities, Identity, VcpValue},
    storage::{atomic_write, BusLock},
};
use std::{cell::RefCell, rc::Rc};

const CAPS: &str = "(prot(monitor)type(LCD)model(U2725QE)vcp(10 12 60(0F 11 19) 66(0F02)))";
fn value(current: u16, maximum: u16) -> VcpValue {
    VcpValue { current, maximum }
}
fn context() -> CacheContext {
    CacheContext {
        edid_digest: "edid".into(),
        connection: "port".into(),
        boot_session: "boot".into(),
    }
}
fn packet(payload: &[u8]) -> Vec<u8> {
    let mut r = vec![0x6e, 0x80 | payload.len() as u8];
    r.extend_from_slice(payload);
    r.push(r.iter().fold(0x50, |a, b| a ^ b));
    r
}
#[test]
fn ddcci_packet_checks() {
    assert_eq!(protocol::request(&[1, 0]), [0x82, 1, 0, 0xbc]);
    assert_eq!(protocol::request(&[1, 0x10]), [0x82, 1, 0x10, 0xac]);
    let p = packet(&[2, 0, 0x10, 0, 0, 100, 0, 53]);
    assert_eq!(protocol::vcp_reply(&p, 0x10).unwrap(), value(53, 100));
    assert!(protocol::vcp_reply(&p, 0x12).is_err());
    assert!(protocol::reply(&p[..6]).is_err());
    let mut corrupt = p;
    corrupt[6] ^= 1;
    assert!(protocol::reply(&corrupt).is_err());
    let unsupported = protocol::vcp_reply(&packet(&[2, 1, 0x66, 0, 0, 0, 0, 0]), 0x66).unwrap_err();
    assert!(unsupported.is::<protocol::Unsupported>());
}
fn edid_fixture() -> Vec<u8> {
    let mut bytes = vec![0; 128];
    bytes[..8].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0]);
    bytes[8..10].copy_from_slice(&[0x10, 0xac]);
    bytes[57] = 0xfc;
    bytes[59..72].copy_from_slice(b"DELL U2725QE\n");
    bytes[75] = 0xff;
    bytes[77..90].copy_from_slice(b"73KM934\n     ");
    bytes[93] = 0xfd;
    bytes[96] = 255; // Binary range descriptor must not be decoded as text.
    checksum_edid(&mut bytes);
    bytes
}
fn checksum_edid(bytes: &mut [u8]) {
    bytes[127] = 0u8.wrapping_sub(bytes[..127].iter().fold(0u8, |a, b| a.wrapping_add(*b)));
}
#[test]
fn edid_identity_validation() {
    let mut bytes = edid_fixture();
    let id = protocol::edid(&bytes).unwrap().unwrap();
    assert_eq!(id.id, "DELL U2725QE:73KM934");
    assert!(protocol::edid(&bytes[..127]).is_err());
    bytes[10] ^= 1;
    assert!(protocol::edid(&bytes).is_err());
    bytes[8] = 0x12;
    checksum_edid(&mut bytes);
    assert!(protocol::edid(&bytes).unwrap().is_none());
}
#[test]
fn capabilities_support_gates() {
    let caps = Capabilities::parse(CAPS).unwrap();
    assert!(caps.auto_brightness("DELL U2725QE"));
    assert!(caps.input(0x19).is_ok());
    assert!(caps.input(0x1b).is_err());
    let unsupported = Capabilities::parse("(vcp(10 12 66(01)))").unwrap();
    assert!(!unsupported.auto_brightness("U2723QE"));
    assert!(unsupported.auto_brightness("DELL U5226KW"));
    for gate in ["0F02", "0D02", "0102", "00F2", "00D2"] {
        assert!(Capabilities::parse(&format!("(vcp(66({gate})))"))
            .unwrap()
            .auto_brightness("X"));
    }
}
#[test]
fn malformed_capabilities_rejected() {
    for text in [
        "",
        "(model(X))",
        "(vcp(10)",
        "(vcp(10 10))",
        "(vcp(XX))",
        "(vcp(60(ZZ)))",
        "(vcp(60(11)))))",
        "(vcp(10))\u{00ff}",
    ] {
        assert!(Capabilities::parse(text).is_err(), "{text}");
    }
}
#[test]
fn auto_preserves_all_unrelated_bits() {
    for old in 0..=u16::MAX {
        for enabled in [true, false] {
            let new = protocol::auto_value(old, enabled);
            assert_eq!(old & !3, new & !3);
            assert_eq!(protocol::auto_state(new), Some(enabled));
        }
    }
    assert_eq!(protocol::auto_state(0x43), Some(true));
    assert_eq!(protocol::auto_state(0x40), None);
}
#[test]
fn percentage_scaling_and_clamping() {
    assert_eq!(protocol::absolute(50, 255).unwrap(), 128);
    assert_eq!(protocol::relative(value(50, 100), 5).unwrap(), 55);
    assert_eq!(protocol::relative(value(128, 255), 5).unwrap(), 141);
    assert_eq!(protocol::relative(value(5, 10), 1).unwrap(), 6);
    assert_eq!(protocol::relative(value(98, 100), 5).unwrap(), 100);
    assert_eq!(protocol::relative(value(2, 100), -5).unwrap(), 0);
    assert!(protocol::relative(value(101, 100), 1).is_err());
    assert!(protocol::absolute(101, 100).is_err());
    assert!(protocol::absolute(50, 0).is_err());
    for d in [-101, 0, 101] {
        assert!(protocol::relative(value(50, 100), d).is_err());
    }
}
#[test]
fn input_roundtrips() {
    for input in [
        "vga",
        "dvi1",
        "dvi2",
        "dp1",
        "dp2",
        "hdmi1",
        "hdmi2",
        "thunderbolt",
        "usbc",
        "0x99",
    ] {
        assert_eq!(
            protocol::input_value(&protocol::input_name(protocol::input_value(input).unwrap()))
                .unwrap(),
            protocol::input_value(input).unwrap()
        );
    }
    assert_eq!(protocol::input_value("HDMI1").unwrap(), 0x11);
    assert!(protocol::input_value("hdmi3").is_err());
}
#[test]
fn cache_hit_expiry_and_context() {
    let temp = tempfile::tempdir().unwrap();
    let cache = CapabilityCache::at(temp.path().into());
    let c = context();
    cache.store(&c, CAPS, 100).unwrap();
    assert_eq!(cache.load(&c, 100).as_deref(), Some(CAPS));
    assert!(cache.load(&c, 99).is_none());
    assert!(cache.load(&c, 86500).is_none());
    for changed in [
        CacheContext {
            connection: "reconnected".into(),
            ..c.clone()
        },
        CacheContext {
            boot_session: "newboot".into(),
            ..c.clone()
        },
        CacheContext {
            edid_digest: "newedid".into(),
            ..c.clone()
        },
        CacheContext {
            boot_session: String::new(),
            ..c.clone()
        },
    ] {
        assert!(cache.load(&changed, 101).is_none());
    }
    cache.invalidate(&c);
    assert!(cache.load(&c, 101).is_none());
}
#[test]
fn corrupt_cache_is_ignored() {
    let temp = tempfile::tempdir().unwrap();
    let cache = CapabilityCache::at(temp.path().into());
    let c = context();
    for data in [b"{".to_vec(), vec![b' '; 32769], b"null".to_vec()] {
        atomic_write(&cache.file(&c), &data).unwrap();
        assert!(cache.load(&c, 101).is_none());
    }
    assert!(cache.store(&c, "broken", 100).is_err());
    let mut c = c;
    c.boot_session.clear();
    cache.store(&c, CAPS, 100).unwrap();
    assert!(cache.load(&c, 100).is_none());
}
#[derive(Default)]
struct MockState {
    current: u16,
    maximum: u16,
    events: Vec<String>,
    fail_read: bool,
    ignore_write: bool,
    caps: String,
}
struct Mock(Rc<RefCell<MockState>>);
impl Transport for Mock {
    fn read(&mut self, code: u8) -> Result<VcpValue> {
        let mut s = self.0.borrow_mut();
        s.events.push(format!("read:{code:02x}"));
        if s.fail_read {
            bail!("read failed");
        }
        Ok(value(s.current, s.maximum))
    }
    fn write(&mut self, code: u8, v: u16) -> Result<()> {
        let mut s = self.0.borrow_mut();
        s.events.push(format!("write:{code:02x}:{v}"));
        if !s.ignore_write {
            s.current = v;
        }
        Ok(())
    }
    fn capabilities(&mut self) -> Result<String> {
        let mut s = self.0.borrow_mut();
        s.events.push("caps".into());
        Ok(s.caps.clone())
    }
}
fn mock(current: u16) -> (Monitor, Rc<RefCell<MockState>>) {
    let s = Rc::new(RefCell::new(MockState {
        current,
        maximum: 100,
        caps: CAPS.into(),
        ..Default::default()
    }));
    (
        Monitor {
            identity: Identity {
                id: "DELL U2725QE:serial".into(),
                model: "DELL U2725QE".into(),
                serial: "serial".into(),
                connected: true,
            },
            context: context(),
            transport: Box::new(Mock(s.clone())),
        },
        s,
    )
}
#[test]
fn relative_operation_is_read_write_read() {
    let (mut m, s) = mock(50);
    assert_eq!(m.level(0x10, None, Some(5)).unwrap().current, 55);
    assert_eq!(s.borrow().events, ["read:10", "write:10:55", "read:10"]);
}
#[test]
fn relative_boundaries_avoid_writes() {
    let (mut m, s) = mock(100);
    assert_eq!(m.level(0x12, None, Some(5)).unwrap().current, 100);
    assert_eq!(s.borrow().events, ["read:12"]);
}
#[test]
fn failed_read_never_writes() {
    let (mut m, s) = mock(50);
    s.borrow_mut().fail_read = true;
    assert!(m.level(0x10, None, Some(5)).is_err());
    assert_eq!(s.borrow().events, ["read:10"]);
}
#[test]
fn ignored_write_is_reported() {
    let (mut m, s) = mock(50);
    s.borrow_mut().ignore_write = true;
    assert!(m.level(0x10, Some(60), None).is_err());
}
#[test]
fn auto_write_requires_capability_and_known_bits() {
    let (mut m, s) = mock(0x42);
    m.auto_brightness(false).unwrap();
    assert_eq!(
        s.borrow().events,
        ["caps", "read:66", "write:66:65", "read:66"]
    );
    let (mut m, s) = mock(0x40);
    assert!(m.auto_brightness(true).is_err());
    assert_eq!(s.borrow().events, ["caps", "read:66"]);
    let (mut m, s) = mock(0x42);
    s.borrow_mut().caps = "(vcp(10 12))".into();
    assert!(m
        .auto_brightness(false)
        .unwrap_err()
        .is::<protocol::Unsupported>());
    assert_eq!(s.borrow().events, ["caps"]);
}
#[test]
fn input_always_validates_fresh_and_does_not_require_readback() {
    let (mut m, s) = mock(0x1919);
    m.input(0x11).unwrap();
    assert_eq!(s.borrow().events, ["caps", "write:60:17"]);
    s.borrow_mut().events.clear();
    assert!(m.input(0x1b).is_err());
    assert_eq!(s.borrow().events, ["caps"]);
}
#[test]
fn selection_refuses_ambiguity() {
    let (m, _) = mock(50);
    let (m2, _) = mock(50);
    let mut monitors = vec![m, m2];
    assert!(select(&mut monitors, None).is_err());
    assert!(select(&mut monitors, Some("U2725QE")).is_err());
    monitors.pop();
    for name in ["U2725QE", "DELL U2725QE", "serial", "DELL U2725QE:serial"] {
        assert!(select(&mut monitors, Some(name)).is_ok());
    }
    assert!(select(&mut monitors, Some("not present")).is_err());
}
#[test]
fn ambiguous_windows_mapping_rejected() {
    assert!(require_unambiguous(1, 1).is_ok());
    for (a, b) in [(0, 1), (1, 0), (2, 1), (1, 2), (2, 2)] {
        assert!(require_unambiguous(a, b).is_err());
    }
}
#[test]
fn numpad_hotkeys_are_distinct_from_the_number_row() {
    for digit in 0..=9 {
        let pad = Chord::parse(&format!("Alt+CTRL+NumPad{digit}")).unwrap();
        assert_eq!(pad.normalized, format!("ctrl+alt+numpad{digit}"));
        let row = Chord::parse(&format!("ctrl+alt+{digit}")).unwrap();
        assert_ne!(pad.hotkey.id(), row.hotkey.id());
    }
    for key in ["numpad", "numpad00", "numpad10", "numpada"] {
        assert!(Chord::parse(&format!("ctrl+alt+{key}")).is_err());
    }
}
#[test]
fn hotkey_normalization_and_invalid_chords() {
    assert_eq!(
        Chord::parse("WIN+Alt+CTRL+1").unwrap().normalized,
        "ctrl+alt+cmd+1"
    );
    for invalid in [
        "a",
        "shift+a",
        "ctrl+ctrl+a",
        "ctrl+",
        "ctrl+f13",
        "hyper+a",
    ] {
        assert!(Chord::parse(invalid).is_err(), "{invalid}");
    }
    for valid in ["ctrl+f1", "alt+return", "ctrl+left", "ctrl+=", "cmd+a"] {
        assert!(Chord::parse(valid).is_ok(), "{valid}");
    }
}
#[test]
fn binding_cycle_and_legacy_config() {
    let binding = Binding::new(
        "ctrl+alt+i",
        "serial".into(),
        vec!["thunderbolt".into(), "hdmi1".into()],
    )
    .unwrap();
    assert_eq!(binding.next(0x1919).unwrap(), 0x11);
    assert_eq!(binding.next(0x1111).unwrap(), 0x19);
    assert_eq!(binding.next(0xff).unwrap(), 0x19);
    assert!(Binding::new("ctrl+1", "s".into(), vec!["hdmi1".into(), "0x11".into()]).is_err());
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("hotkeys.json");
    atomic_write(&p,br#"{"version":1,"bindings":[{"key":"alt+ctrl+cmd+1","monitor":"DELL U2725QE:73KM934","inputs":["thunderbolt"]}]}"#).unwrap();
    let config = Config::from_path(&p).unwrap();
    assert_eq!(config.bindings[0].key, "ctrl+alt+cmd+1");
    assert_eq!(config.bindings[0].monitor, "DELL U2725QE:73KM934");
}
#[test]
fn invalid_config_is_not_overwritten() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("hotkeys.json");
    for text in [
        r#"{"version":2,"bindings":[]}"#,
        r#"{"version":1,"bindings":[{"key":"ctrl+1","monitor":"x","inputs":[]}]}"#,
        r#"{"version":1,"bindings":[{"key":"ctrl+alt+1","monitor":"x","inputs":["hdmi1"]},{"key":"alt+ctrl+1","monitor":"x","inputs":["hdmi1"]}]}"#,
        "{",
    ] {
        atomic_write(&p, text.as_bytes()).unwrap();
        assert!(Config::from_path(&p).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), text);
    }
}
#[test]
fn atomic_replace_and_lock_release() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("nested/file");
    atomic_write(&p, b"first").unwrap();
    atomic_write(&p, b"second").unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), b"second");
    let lock = tmp.path().join("ddc.lock");
    drop(BusLock::at(&lock).unwrap());
    drop(BusLock::at(&lock).unwrap());
}

#[test]
fn contended_lock_waits_and_then_acquires() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("ddc.lock");
    let first = BusLock::at(&path).unwrap();
    let (ready, wait) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        ready.send(()).unwrap();
        let start = std::time::Instant::now();
        let _second = BusLock::at(&path).unwrap();
        start.elapsed()
    });
    wait.recv().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
    drop(first);
    assert!(worker.join().unwrap() >= std::time::Duration::from_millis(100));
}

#[test]
fn runner_lock_rejects_duplicates_and_releases() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("runner.lock");
    let first = BusLock::try_at(&path).unwrap();
    assert!(BusLock::try_at(&path).is_err());
    drop(first);
    assert!(BusLock::try_at(&path).is_ok());
}
#[test]
fn task_xml_paths_are_escaped_and_user_scoped() {
    assert_eq!(windows_normal_path(r"\\?\C:\app.exe"), r"C:\app.exe");
    assert_eq!(
        windows_normal_path(r"\\?\UNC\server\share\app.exe"),
        r"\\server\share\app.exe"
    );
    let xml = task_xml(
        "DOMAIN\\user & x",
        r"C:\My App\dellctl.exe",
        r"C:\A&B\config.json",
        r"C:\log.txt",
    );
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let text = |name| {
        doc.descendants()
            .find(|n| n.has_tag_name(name))
            .unwrap()
            .text()
            .unwrap()
    };
    assert_eq!(text("UserId"), "DOMAIN\\user & x");
    assert_eq!(text("LogonType"), "InteractiveToken");
    assert_eq!(text("RunLevel"), "LeastPrivilege");
    assert_eq!(text("Command"), r"C:\My App\dellctl.exe");
    assert_eq!(
        text("Arguments"),
        r#"--config "C:\A&B\config.json" hotkeys run --log-file "C:\log.txt""#
    );
    assert_eq!(windows_quote("a\\\"b\\"), "\"a\\\\\\\"b\\\\\"");
}
#[test]
fn cli_rejects_invalid_commands_before_hardware() {
    for args in [
        vec!["list", "--brief", "--refresh"],
        vec!["status", "--brief"],
        vec!["inc", "brightness", "0"],
        vec!["dec", "contrast", "101"],
        vec!["inc", "brightness", "-5"],
        vec!["inc", "auto-brightness"],
        vec!["set", "brightness", "101"],
        vec!["set", "auto-brightness", "yes"],
        vec!["input", "hdmi3"],
        vec!["hotkeys", "bind", "--key", "ctrl+1", "--monitor", "x"],
        vec!["list", "--dry-run"],
        vec!["set", "brightness", "10", "--dry-run"],
    ] {
        assert!(
            Cli::try_parse_from(std::iter::once("dellctl").chain(args.clone())).is_err(),
            "{args:?}"
        );
    }
}
#[test]
fn cli_accepts_compatible_commands() {
    for args in [
        vec!["list", "--json", "--timings"],
        vec!["status", "--monitor", "U2723QE", "--refresh"],
        vec!["increase", "brightness"],
        vec!["dec", "contrast", "3", "--monitor", "serial"],
        vec!["set", "brightness", "40", "--monitor", "serial"],
        vec!["set", "--monitor", "serial", "auto-brightness", "off"],
        vec![
            "hotkeys",
            "bind",
            "--key",
            "ctrl+alt+1",
            "--monitor",
            "X",
            "--cycle",
            "hdmi1,thunderbolt",
        ],
        vec![
            "--config",
            "test.json",
            "hotkeys",
            "run",
            "--log-file",
            "log.txt",
        ],
    ] {
        assert!(
            Cli::try_parse_from(std::iter::once("dellctl").chain(args.clone())).is_ok(),
            "{args:?}"
        );
    }
}
