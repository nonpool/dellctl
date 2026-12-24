use std::process::Command;
#[test]
fn binary_smoke_without_hardware() {
    let tmp = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_dellctl"))
            .env("DELLCTL_CONFIG", tmp.path().join("hotkeys.json"))
            .args(args)
            .output()
            .unwrap()
    };
    assert!(run(&["--help"]).status.success());
    assert!(run(&["--version"]).status.success());
    let out = run(&["hotkeys", "list", "--json"]);
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v, serde_json::json!({"version":1,"bindings":[]}));
    for args in [
        vec!["unknown"],
        vec!["inc", "brightness", "0"],
        vec!["set", "contrast", "101"],
        vec!["hotkeys", "check"],
        vec!["hotkeys", "unbind", "--key", "ctrl+ctrl+a"],
    ] {
        let out = run(&args);
        assert!(!out.status.success(), "{args:?}");
        assert!(!out.stderr.is_empty());
    }
}
