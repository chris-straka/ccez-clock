use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Local};
use serde_json::{Map, Value, json};

const DAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

pub fn days(input: &str) -> Option<Vec<&'static str>> {
    let words = input.to_ascii_lowercase().replace(' ', "");
    match words.as_str() {
        "once" | "none" => return Some(vec![]),
        "daily" | "everyday" | "every-day" | "all" => return Some(DAYS.to_vec()),
        "weekdays" => return Some(DAYS[..5].to_vec()),
        "weekends" | "weekend" => return Some(DAYS[5..].to_vec()),
        _ => {}
    }
    let index = |word: &str| DAYS.iter().position(|d| word.starts_with(d));
    let mut used = [false; 7];
    for part in words.split(',') {
        let mut range = part.split('-');
        let mut day = index(range.next()?)?;
        let end = match range.next() {
            Some(d) => index(d)?,
            None => day,
        };
        if range.next().is_some() {
            return None;
        }
        loop {
            used[day] = true;
            if day == end {
                break;
            }
            day = (day + 1) % 7;
        }
    }
    Some(
        DAYS.into_iter()
            .zip(used)
            .filter_map(|(d, yes)| yes.then_some(d))
            .collect(),
    )
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn absolute(s: &str) -> Option<String> {
    let (h, m) = s.split_once(':')?;
    if !digits(h)
        || h.len() > 2
        || !digits(m)
        || m.len() != 2
        || h.parse::<u8>().ok()? > 23
        || m.parse::<u8>().ok()? > 59
    {
        return None;
    }
    Some(format!("{h:0>2}:{m}"))
}

/// Round up only if the clock isn't exactly on a minute. The most recent
/// phone offset takes precedence over the computer's local timezone.
pub fn relative(input: &str, now: i64, offset_min: Option<i64>) -> Result<String> {
    let minutes = input
        .strip_prefix('+')
        .filter(|s| digits(s) && s.len() <= 4)
        .and_then(|s| s.parse::<i64>().ok())
        .context("relative alarms need +minutes (1 to 4 digits)")?;
    let delta = minutes * 60_000 + (60_000 - now.rem_euclid(60_000)) % 60_000;
    let t = now.checked_add(delta).context("alarm time out of range")?;
    if let Some(offset) = offset_min {
        ensure!(
            (-1440..1440).contains(&offset),
            "invalid UTC offset from phone"
        );
        let minute = (t.div_euclid(60_000) + offset).rem_euclid(1440);
        return Ok(format!("{:02}:{:02}", minute / 60, minute % 60));
    }
    let local = DateTime::from_timestamp_millis(t)
        .context("alarm time out of range")?
        .with_timezone(&Local);
    Ok(local.format("%H:%M").to_string())
}

/// Only specified fields are patched. The phone resolves relative times itself over ADB.
pub fn fields(words: &[String], edit: bool, adb: bool) -> Result<Map<String, Value>> {
    let mut f = Map::new();
    let mut args = words.iter();
    while let Some(w) = args.next() {
        let mut next = || args.next().with_context(|| format!("{w} needs a value"));
        let (key,val)=match w.as_str() {
            "--label" => ("label",json!(next()?)),
            "--sound" => ("sound",json!(next()?)),
            "--snooze" => {
                let n=next()?.parse::<u8>().ok().filter(|n|(1..=60).contains(n)).context("snooze is 1 to 60 minutes")?;
                ("snooze",json!(n))
            }
            "--vibrate" | "--no-vibrate" => ("vibrate",json!(w=="--vibrate")),
            "--on" | "--off" => ("enabled",json!(w=="--on")),
            _ if w.starts_with('+') || w.contains(':') => {
                let t=if let Some(rel)=w.strip_prefix('+').filter(|s|digits(s) && s.len()<=4) {
                    format!("+{rel}")
                } else {
                    absolute(w).with_context(||format!("time is HH:MM or +minutes, not {w:?}"))?
                };
                ("time",if adb {json!(w)} else {json!(t)})
            }
            _ => ("days",json!(days(w).with_context(||format!("don't know {w:?} (a time, days like weekdays or mon,wed, or --label/--sound/--snooze/--no-vibrate/--off)"))?)),
        };
        f.insert(key.into(), val);
    }
    if !edit {
        ensure!(
            f.contains_key("time"),
            "add needs a time: HH:MM or +minutes"
        );
    }
    if edit && (f.contains_key("days") || f.contains_key("time")) {
        f.entry("enabled").or_insert(json!(true));
    }
    Ok(f)
}

pub fn live(mut alarms: Vec<Value>) -> Result<Vec<Value>> {
    for a in &alarms {
        let id = a["id"].as_str().context("alarm is missing an ID")?;
        ensure!(
            !id.is_empty()
                && id.len() <= 40
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')),
            "invalid alarm ID from server"
        );
        ensure!(
            a.get("deleted").is_none_or(Value::is_boolean),
            "invalid deletion flag for {id}"
        );
    }
    alarms.retain(|a| a["deleted"] != true);
    for a in &alarms {
        ensure!(
            a["time"].as_str().and_then(absolute).is_some() && a["enabled"].is_boolean(),
            "invalid alarm data from server"
        );
    }
    alarms.sort_by(|a, b| a["time"].as_str().cmp(&b["time"].as_str()));
    Ok(alarms)
}

pub fn find_id<'a>(alarms: &'a [Value], prefix: &str) -> Result<&'a str> {
    ensure!(!prefix.is_empty(), "which alarm? an id from clock list");
    let mut ids = alarms
        .iter()
        .filter_map(|a| a["id"].as_str())
        .filter(|id| id.starts_with(prefix));
    let first = ids.next().with_context(|| format!("no alarm {prefix}"))?;
    if first == prefix {
        return Ok(first);
    }
    let mut count = 1;
    for id in ids {
        if id == prefix {
            return Ok(id);
        }
        count += 1;
    }
    ensure!(count == 1, "{prefix} matches {count} alarms");
    Ok(first)
}

pub fn show(a: &Value) -> Result<String> {
    let id = a["id"].as_str().context("missing ID")?;
    let time = a["time"].as_str().context("missing alarm time")?;
    let state = if a["enabled"].as_bool().context("missing enabled flag")? {
        "on "
    } else {
        "off"
    };
    let d: Vec<String> = serde_json::from_value(a["days"].clone()).context("invalid alarm days")?;
    let text = match d.as_slice() {
        [] => "once".into(),
        d if d == DAYS => "daily".into(),
        d if d == &DAYS[..5] => "weekdays".into(),
        d if d == &DAYS[5..] => "weekends".into(),
        d => d.join(","),
    };
    let label = a["label"].as_str().unwrap_or_default();
    Ok(format!("{id}  {time}  {state}  {text:<9}  {label}")
        .trim_end()
        .to_owned())
}
