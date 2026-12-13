//! Android content-provider transport. Resolve one device for the entire
//! operation, including every setup step and its final status check.
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use clock_core::alarm;
use serde_json::Value;
use std::{
    env, fs,
    io::{self, Read, Seek, Write},
    path::Path,
    process::{Command, ExitStatus, Stdio},
    time::Duration,
};
use tempfile::{NamedTempFile, tempfile};
use wait_timeout::ChildExt;

const URI: &str = "content://uk.ccez.clock.control";
const LIMIT: u64 = 32 * 1024 * 1024;

fn read(mut src: impl Read) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    src.by_ref().take(LIMIT + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= LIMIT, "device data exceeds 32 MiB");
    Ok(data)
}

struct Answer {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: String,
}

// Anonymous files avoid blocking on a full pipe while waiting for a
// bounded response. In particular, restore may be larger than a pipe.
fn execute(args: &[&str], input: Option<&[u8]>) -> Result<Answer> {
    let mut out = tempfile()?;
    let mut err = tempfile()?;
    let stdin = if let Some(bytes) = input {
        let mut file = tempfile()?;
        file.write_all(bytes)?;
        file.rewind()?;
        Stdio::from(file)
    } else {
        Stdio::null()
    };
    let mut child = Command::new("adb")
        .args(args)
        .stdin(stdin)
        .stdout(out.try_clone()?)
        .stderr(err.try_clone()?)
        .spawn()
        .context("couldn't start adb")?;
    let status = match child.wait_timeout(Duration::from_secs(45)) {
        Ok(Some(status)) => status,
        other => {
            let _ = child.kill();
            let _ = child.wait();
            other.context("wait for adb")?;
            bail!("adb timed out after 45 seconds. Check device state before retrying");
        }
    };
    out.rewind()?;
    err.rewind()?;
    Ok(Answer {
        status,
        stdout: read(out)?,
        stderr: String::from_utf8_lossy(&read(err)?).trim().to_owned(),
    })
}

fn select() -> Result<String> {
    if let Some(value) = env::var_os("CLOCK_SERIAL").filter(|s| !s.is_empty()) {
        return value
            .into_string()
            .map_err(|_| anyhow::anyhow!("invalid CLOCK_SERIAL"));
    }
    let out = execute(&["devices"], None)?;
    ensure!(out.status.success(), "adb devices failed: {}", out.stderr);
    let text = String::from_utf8(out.stdout)?;
    let devices: Vec<_> = text
        .lines()
        .filter_map(|s| s.strip_suffix("\tdevice"))
        .collect();
    match devices.as_slice() {
        [] => bail!("no device: plug it in or start an emulator"),
        [only] => Ok(only.to_string()),
        _ => bail!("several devices ({}); set CLOCK_SERIAL", devices.join(", ")),
    }
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn reply(text: &str) -> Result<String> {
    if text.contains("Could not find provider") || text.contains("Unknown authority") {
        bail!("ccez-clock isn't installed on that device");
    }
    for key in ["error", "out"] {
        if let Some((_, rest)) = text.split_once(&format!("{key}=")) {
            let encoded = rest.split([',', '}']).next().unwrap_or_default().trim();
            let bytes = STANDARD
                .decode(encoded)
                .context("invalid base64 in device response")?;
            let answer = String::from_utf8(bytes).context("invalid text in device response")?;
            if key == "error" {
                bail!("{answer}");
            }
            return Ok(answer);
        }
    }
    bail!(
        "unexpected answer from the device: {}",
        text.trim().chars().take(300).collect::<String>()
    )
}

fn call(serial: &str, method: &str, arg: Option<&str>, value: Option<&str>) -> Result<String> {
    let mut cmd = format!("content call --uri {URI} --method {method}");
    if let Some(arg) = arg {
        cmd.push_str(&format!(" --arg {}", quote(arg)));
    }
    if let Some(v) = value {
        cmd.push_str(&format!(" --extra value:s:{}", quote(&STANDARD.encode(v))));
    }
    let r = execute(&["-s", serial, "shell", &cmd], None)?;
    let text = String::from_utf8(r.stdout)?;
    ensure!(
        r.status.success(),
        "adb {method} failed ({}): {}",
        r.status,
        r.stderr
    );
    reply(&text).with_context(|| format!("device {method} failed"))
}

fn backup_data(data: &[u8]) -> Result<()> {
    let v: Value = serde_json::from_slice(data).context("invalid backup JSON")?;
    ensure!(v["ccez-clock-backup"] == 1, "not a ccez-clock backup");
    ensure!(
        v["settings"].is_object() || v["alarms"].is_array(),
        "nothing to restore"
    );
    Ok(())
}

fn transfer(cmd: &str, file: Option<&str>) -> Result<()> {
    if cmd == "restore" {
        let data = match file {
            Some(path) => read(fs::File::open(path).with_context(|| format!("open {path}"))?)?,
            None => read(io::stdin().lock())?,
        };
        backup_data(&data)?;
        let out = execute(
            &[
                "-s",
                &select()?,
                "shell",
                &format!("content write --uri {URI}/restore"),
            ],
            Some(&data),
        )?;
        ensure!(
            out.status.success() && out.stderr.is_empty() && out.stdout.is_empty(),
            "restore failed: {} {}",
            out.stderr,
            String::from_utf8_lossy(&out.stdout)
        );
        println!("sent; \x60clock log\x60 says how it went");
        return Ok(());
    }
    let r = execute(
        &[
            "-s",
            &select()?,
            "exec-out",
            "content",
            "read",
            "--uri",
            &format!("{URI}/backup"),
        ],
        None,
    )?;
    ensure!(r.status.success(), "backup failed: {}", r.stderr);
    backup_data(&r.stdout).context("backup failed")?;
    if let Some(path) = file {
        let parent = Path::new(path).parent().context("missing backup folder")?;
        let mut staged = NamedTempFile::new_in(parent)?;
        staged.write_all(&r.stdout)?;
        staged.as_file().sync_all()?;
        staged
            .persist(path)
            .with_context(|| format!("write backup to {path}"))?;
        println!("wrote {path}");
    } else {
        io::stdout().lock().write_all(&r.stdout)?;
    }
    Ok(())
}

fn setup(serial: &str) -> Result<()> {
    let steps = [
        (
            "notifications",
            "pm grant uk.ccez.clock android.permission.POST_NOTIFICATIONS",
        ),
        (
            "battery optimization off",
            "cmd deviceidle whitelist +uk.ccez.clock",
        ),
        (
            "background allowed",
            "cmd appops set uk.ccez.clock RUN_ANY_IN_BACKGROUND allow",
        ),
        (
            "full-screen alarms",
            "cmd appops set uk.ccez.clock USE_FULL_SCREEN_INTENT allow",
        ),
        (
            "exact alarms (Android 12)",
            "cmd appops set uk.ccez.clock SCHEDULE_EXACT_ALARM allow",
        ),
    ];
    for (label, step) in steps {
        let r = execute(&["-s", serial, "shell", step], None)?;
        if r.status.success() {
            println!("ok    {label}");
        } else {
            let message = format!("{}{}", String::from_utf8_lossy(&r.stdout), r.stderr);
            println!(
                "fail  {label}: {}",
                message.trim().lines().next().unwrap_or("unknown error")
            );
        }
    }
    let result: Value = serde_json::from_str(&call(serial, "status", None, None)?)?;
    let health = result["health"]
        .as_object()
        .context("missing phone checks")?;
    println!(
        "\nphone checks: {}",
        health
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(" ")
    );
    println!(
        "by hand on a Samsung: Settings > Battery > Background usage limits > Never auto sleeping apps > add Clock"
    );
    Ok(())
}

pub fn run(cmd: &str, args: &[String]) -> Result<()> {
    let first = args.first().map(String::as_str);
    let (arg, value) = match cmd {
        "setup" => return setup(&select()?),
        "backup" | "restore" => return transfer(cmd, first),
        "add" | "edit" => {
            let (id, words) = if cmd == "edit" {
                (
                    Some(
                        first
                            .context("which alarm? an id from clock list")?
                            .to_owned(),
                    ),
                    &args[1..],
                )
            } else {
                (None, args)
            };
            let fields = alarm::fields(words, cmd == "edit", true)?;
            (id, Some(serde_json::to_string(&fields)?))
        }
        "timer" => (
            first.map(|t| match t {
                "status" | "pause" | "resume" | "cancel" | "add" => t.to_owned(),
                _ => format!("start {t}"),
            }),
            None,
        ),
        "set" => {
            ensure!(args.len() >= 2, "set needs a setting and a value");
            (Some(args[0].clone()), Some(args[1..].join(" ")))
        }
        "token" => (None, Some(first.unwrap_or_default().to_owned())),
        "enable" | "disable" | "delete" | "ring" => {
            (Some(first.context("missing alarm ID")?.to_owned()), None)
        }
        "get" | "log" => (args.first().cloned(), None),
        "list" | "status" | "schema" | "dump" | "next" | "ringing" | "update" | "dismiss"
        | "snooze" | "sync" => (None, None),
        _ => bail!("unknown device command"),
    };
    let result = call(&select()?, cmd, arg.as_deref(), value.as_deref())?;
    println!("{result}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn device_messages_are_checked_and_errors_take_priority() {
        assert_eq!(reply("Result: Bundle[{out=YWJj}]").unwrap(), "abc");
        assert!(
            reply("Bundle[{out=b2s=, error=YmFk}]")
                .unwrap_err()
                .to_string()
                .contains("bad")
        );
        for s in [
            "out=!!!",
            "error=bad",
            "missing",
            "Unknown authority",
            "Could not find provider",
        ] {
            assert!(reply(s).is_err());
        }
        assert_eq!(quote("a'b"), "'a'\\''b'");
    }

    #[test]
    fn invalid_backup_cannot_replace_a_good_file() {
        for bad in [
            "",
            "{}",
            "false",
            r#"{"ccez-clock-backup":1}"#,
            r#"{"ccez-clock-backup":2,"alarms":[]}"#,
        ] {
            assert!(backup_data(bad.as_bytes()).is_err());
        }
        assert!(backup_data(br#"{"ccez-clock-backup":1,"alarms":[]}"#).is_ok());
    }
}
