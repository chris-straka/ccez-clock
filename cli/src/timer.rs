use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

const SYNTAX: &str = "durations look like 90, 5m, 1h30m, 2m30s";
pub fn duration(input: &str) -> Result<i64> {
    let mut rest = input;
    let mut sum = 0_i64;
    ensure!(!rest.is_empty(), SYNTAX);
    for (unit, multiplier) in [('h', 3_600_000), ('m', 60_000), ('s', 1000)] {
        let Some((n, tail)) = rest
            .split_once(unit)
            .or_else(|| (unit == 's' && rest == input).then_some((rest, "")))
        else {
            continue;
        };
        ensure!(
            !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()),
            SYNTAX
        );
        let ms = n
            .parse::<i64>()
            .ok()
            .and_then(|x| x.checked_mul(multiplier))
            .context("duration is too large")?;
        sum = sum.checked_add(ms).context("duration is too large")?;
        rest = tail;
    }
    ensure!(rest.is_empty(), SYNTAX);
    ensure!(sum > 0, "a duration is more than 0");
    Ok(sum)
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum State {
    #[default]
    Idle,
    Running,
    Paused,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Timer {
    pub state: State,
    pub total: i64,
    pub ends_at: i64,
    pub remaining: i64,
    pub at: i64,
}

fn add(a: i64, b: i64) -> Result<i64> {
    a.checked_add(b).context("timer value out of range")
}

pub fn display(ms: i64) -> String {
    let seconds = (ms.max(0) as u64).div_ceil(1000);
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

impl Timer {
    pub fn check(&self) -> Result<()> {
        ensure!(self.total >= 0 && self.remaining >= 0, "negative timer");
        ensure!(
            self.state != State::Running
                || DateTime::from_timestamp_millis(self.ends_at).is_some() && self.ends_at > 0,
            "invalid timer end time"
        );
        Ok(())
    }
    pub fn apply(self, command: &str, now: i64) -> Result<Self> {
        self.check()?;
        let mut next = Self {
            at: now,
            ..Default::default()
        };
        match command {
            "pause" => {
                ensure!(self.state == State::Running, "the timer isn't running");
                next.state = State::Paused;
                next.remaining = self.ends_at.saturating_sub(now).max(0);
                next.total = self.total;
            }
            "resume" => {
                ensure!(self.state == State::Paused, "the timer isn't paused");
                next.state = State::Running;
                next.ends_at = add(now, self.remaining)?;
                next.total = self.total;
            }
            "cancel" => {}
            "add" if self.state != State::Idle => {
                next = Self {
                    at: now,
                    total: add(self.total, 60_000)?,
                    ..self
                };
                if self.state == State::Running {
                    next.ends_at = add(self.ends_at.max(now), 60_000)?;
                } else {
                    next.remaining = add(self.remaining, 60_000)?;
                }
            }
            _ => {
                next.state = State::Running;
                next.total = if command == "add" {
                    60_000
                } else {
                    duration(command)?
                };
                next.ends_at = add(now, next.total)?;
            }
        }
        next.check()?;
        Ok(next)
    }

    pub fn text(&self, now: i64) -> Result<String> {
        self.check()?;
        Ok(match self.state {
            State::Idle => "idle".into(),
            State::Paused => format!("paused, {} left", display(self.remaining)),
            State::Running => {
                let end = DateTime::from_timestamp_millis(self.ends_at)
                    .context("invalid timer end time")?
                    .with_timezone(&Local);
                format!(
                    "running, {} left (rings {})",
                    display(self.ends_at.saturating_sub(now)),
                    end.format("%-I:%M:%S %p")
                )
            }
        })
    }
}
