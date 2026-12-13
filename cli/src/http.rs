//! Clock's JSON service. Never follow a redirect with a token or retry a write.
use anyhow::{Context, Result, bail, ensure};
use chrono::Utc;
use clock_core::{alarm, timer::Timer};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::{env, fs, io::ErrorKind, time::Duration};
use ureq::{Agent, http::Request};

fn now() -> i64 {
    Utc::now().timestamp_millis()
}

fn setting(var: &str, name: &str) -> Result<Option<String>> {
    match env::var(var) {
        Ok(s) if !s.is_empty() => return Ok(Some(s)),
        Err(env::VarError::NotUnicode(_)) => bail!("invalid {var}"),
        _ => {}
    }
    let file = env::home_dir()
        .context("home directory unavailable")?
        .join(".config/ccez-clock")
        .join(name);
    match fs::read_to_string(&file) {
        Ok(v) => Ok(Some(v.trim().to_owned()).filter(|v| !v.is_empty())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("read {}", file.display())),
    }
}
struct Server {
    base: String,
    token: Option<String>,
    agent: Agent,
}
impl Server {
    fn connect() -> Result<Self> {
        let base = setting("CLOCK_SERVER", "server")?.context(
            "no clock server: set CLOCK_SERVER or write its URL to ~/.config/ccez-clock/server",
        )?;
        let uri = base
            .parse::<ureq::http::Uri>()
            .context("invalid clock server URL")?;
        ensure!(
            matches!(uri.scheme_str(), Some("https" | "http"))
                && uri.authority().is_some()
                && !base.contains(['@', '#', '?']),
            "use a plain HTTP or HTTPS server URL"
        );
        let agent = Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15)))
            .http_status_as_error(false)
            .max_redirects(0)
            .build()
            .into();
        Ok(Self {
            base: base.trim_end_matches('/').to_owned(),
            token: setting("CLOCK_TOKEN", "token")?,
            agent,
        })
    }
    fn send<T: DeserializeOwned>(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<T> {
        let mut req = Request::builder()
            .method(method)
            .uri(format!("{}{path}", self.base))
            .header("content-type", "application/json");
        if let Some(t) = &self.token {
            req = req.header("authorization", format!("Bearer {t}"));
        }
        let mut response = match body {
            Some(v) => self.agent.run(req.body(serde_json::to_vec(&v)?)?),
            None => self.agent.run(req.body(())?),
        }
        .with_context(|| {
            format!("can't reach the clock server (on the tailnet?) for {method} {path}")
        })?;
        let status = response.status();
        let bytes = response
            .body_mut()
            .with_config()
            .limit(16 * 1024 * 1024)
            .read_to_vec()
            .context("incomplete clock server reply")?;
        if !status.is_success() {
            if let Ok(v) = serde_json::from_slice::<Value>(&bytes)
                && let Some(msg) = v["error"].as_str()
            {
                bail!("{msg}");
            }
            let text = String::from_utf8_lossy(&bytes);
            bail!(
                "{} {}",
                status.as_u16(),
                text.chars().take(500).collect::<String>()
            );
        }
        serde_json::from_slice(&bytes)
            .with_context(|| format!("invalid reply from {method} {path}"))
    }

    fn alarms(&self, method: &str, path: &str, payload: Option<Value>) -> Result<Vec<Value>> {
        #[derive(serde::Deserialize)]
        struct Reply {
            alarms: Vec<Value>,
        }
        Ok(self.send::<Reply>(method, path, payload)?.alarms)
    }

    fn list(&self) -> Result<Vec<Value>> {
        alarm::live(self.alarms("GET", "/alarms", None)?)
    }

    fn change(&self, cmd: &str, args: &[String]) -> Result<String> {
        let edit = cmd != "add";
        let prefix = if edit {
            Some(args.first().context("which alarm? an id from clock list")?)
        } else {
            None
        };
        let mut fields = match cmd {
            "add" | "edit" => alarm::fields(&args[usize::from(edit)..], edit, false)?,
            "enable" | "disable" => {
                serde_json::Map::from_iter([("enabled".into(), json!(cmd == "enable"))])
            }
            _ => serde_json::Map::new(),
        };
        if let Some(time) = fields
            .get("time")
            .and_then(Value::as_str)
            .filter(|s| s.starts_with('+'))
        {
            let offset = self
                .send::<Value>("GET", "/phone", None)
                .ok()
                .and_then(|r| r["phones"][0]["state"]["offset_min"].as_i64());
            if offset.is_none() {
                eprintln!("phone offset unavailable, using the computer's local time");
            }
            let resolved = alarm::relative(time, now(), offset)?;
            fields.insert("time".into(), json!(resolved));
        }
        let (method, path, id) = if let Some(prefix) = prefix {
            let list = self.list()?;
            let id = alarm::find_id(&list, prefix)?.to_owned();
            (
                if cmd == "delete" { "DELETE" } else { "PATCH" },
                format!("/alarms/{id}"),
                id,
            )
        } else {
            let mut bytes = [0u8; 10];
            getrandom::fill(&mut bytes).context("generate alarm ID")?;
            let id: String = bytes
                .iter()
                .map(|b| b"0123456789abcdefghijklmnopqrstuvwxyz"[(b % 36) as usize] as char)
                .collect();
            fields.insert("id".into(), json!(id));
            fields.entry("days").or_insert(json!([]));
            fields.entry("enabled").or_insert(json!(true));
            fields.insert("at".into(), json!(now()));
            ("POST", "/alarms".into(), id)
        };
        let result = self.alarms(
            method,
            &path,
            (cmd != "delete").then_some(Value::Object(fields)),
        )?;
        let [saved] = result.as_slice() else {
            bail!("expected a single alarm in the server reply")
        };
        ensure!(saved["id"] == id, "server replied with a different alarm");
        if cmd == "delete" {
            ensure!(
                saved["deleted"] == true,
                "server did not confirm deletion of {id}"
            );
            Ok(format!("deleted {id}"))
        } else {
            ensure!(saved["deleted"] != true, "server returned a deleted alarm");
            alarm::show(saved)
        }
    }
    fn timer(&self, arg: Option<&str>) -> Result<String> {
        let start = now();
        let current: Timer = self.send("GET", "/timer", None)?;
        let t = match arg {
            None | Some("status") => current,
            Some(command) => {
                let next = current.apply(command, start)?;
                self.send("POST", "/timer", Some(serde_json::to_value(next)?))?
            }
        };
        t.text(now())
    }
}

fn phone(r: Value, as_json: bool) -> Result<String> {
    let phones = r["phones"]
        .as_array()
        .context("missing phones in server reply")?;
    if as_json {
        return Ok(serde_json::to_string_pretty(&r)?);
    }
    if phones.is_empty() {
        return Ok("no phone has synced yet".into());
    }
    let mut lines = Vec::new();
    for p in phones {
        let device = p["device"].as_str().context("missing device name")?;
        let seen = p["seen"].as_i64().context("missing last report time")?;
        let s = &p["state"];
        let seconds = (now().saturating_sub(seen) as f64 / 1000.).round();
        let elapsed = if seconds < 90. {
            format!("{seconds} s")
        } else if seconds < 5400. {
            format!("{} min", (seconds / 60.).round())
        } else {
            format!("{} h", (seconds / 3600.).round())
        };
        let mut line = format!(
            "{device}: seen {elapsed} ago, {}, next {}",
            s["version"].as_str().unwrap_or("?"),
            s["next"].as_str().unwrap_or("none")
        );
        if let Some(kind) = s["ringing"]["kind"].as_str() {
            line.push_str(&format!(", RINGING {kind}"));
        }
        let bad: Vec<_> = s["health"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, v)| k.as_str() != "alarm_volume_pct" && **v == false)
            .map(|(k, _)| k.as_str())
            .collect();
        if !bad.is_empty() {
            line.push_str(&format!(", needs: {}", bad.join(" ")));
        }
        lines.push(line);
    }
    Ok(lines.join("\n"))
}

pub fn run(cmd: &str, args: &[String], as_json: bool) -> Result<String> {
    let server = Server::connect()?;
    match cmd {
        "list" => {
            let alarms = server.list()?;
            if as_json {
                Ok(serde_json::to_string_pretty(&alarms)?)
            } else if alarms.is_empty() {
                Ok("no alarms".into())
            } else {
                Ok(alarms
                    .iter()
                    .map(alarm::show)
                    .collect::<Result<Vec<_>>>()?
                    .join("\n"))
            }
        }
        "phone" => phone(server.send("GET", "/phone", None)?, as_json),
        "timer" => server.timer(args.first().map(String::as_str)),
        "add" | "edit" | "enable" | "disable" | "delete" => server.change(cmd, args),
        _ => bail!("unknown server command"),
    }
}
