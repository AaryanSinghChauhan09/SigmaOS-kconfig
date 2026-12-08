//! kconfig — multicall CLI over system backend(s).
use std::env;
use std::ffi::OsString;
use std::process::ExitCode;

const B0: &[&str] = &["syncconfig", "conf", "make"];
const B1: &[&str] = &["oldconfig", "conf", "make"];
const B2: &[&str] = &["olddefconfig", "conf", "make"];
const B3: &[&str] = &["menuconfig", "nconfig", "conf", "make"];
const B4: &[&str] = &[
    "conf",
    "olddefconfig",
    "menuconfig",
    "nconfig",
    "syncconfig",
    "make",
];
const MAP: &[(&str, &[&str])] = &[
    ("syncconfig", B0),
    ("oldconfig", B1),
    ("olddefconfig", B2),
    ("menuconfig", B3),
    ("*", B4),
];

fn try_run(backends: &[&str], args: &[OsString]) -> ExitCode {
    for b in backends {
        match kconfig::run_backend(b, args) {
            Ok(Some(st)) => return ExitCode::from(if st.success() { 0 } else { 1 }),
            Ok(None) => continue,
            Err(e) => {
                eprintln!("kconfig: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    eprintln!("kconfig: no backend found (tried: {})", backends.join(", "));
    ExitCode::FAILURE
}

fn main() -> ExitCode {
    let argv0 = env::args().next().unwrap_or_default();
    let base = std::path::Path::new(&argv0)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    let mut args: Vec<OsString> = env::args_os().skip(1).collect();
    if MAP.iter().any(|(c, _)| *c == base) {
        let backends: &[&str] = MAP
            .iter()
            .find(|(c, _)| *c == base)
            .map(|(_, b)| *b)
            .unwrap_or(&[]);
        return try_run(backends, &args);
    }
    if !args.is_empty() {
        let first = args[0].to_string_lossy().to_string();
        if let Some((_, backends)) = MAP.iter().find(|(c, _)| *c == first) {
            args.remove(0);
            return try_run(backends, &args);
        }
    }
    let backends: &[&str] = MAP
        .iter()
        .find(|(c, _)| *c == "*")
        .map(|(_, b)| *b)
        .unwrap_or(&[]);
    if backends.is_empty() {
        eprintln!("usage: kconfig <command> [args]");
        return ExitCode::from(2);
    }
    try_run(backends, &args)
}
