//! Offline assertions for the emulator scripts. No device or alarm access.
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{env, fs, io};

fn suite(xml: &str) -> Result<(u64, u64)> {
    let doc = roxmltree::Document::parse(xml)?;
    let root = doc.root_element();
    let n = root.attribute("tests").context("No test count")?.parse()?;
    let failures = root
        .attribute("failures")
        .context("No failure count")?
        .parse::<u64>()?;
    let errors = root.attribute("errors").unwrap_or("0").parse::<u64>()?;
    Ok((n, failures + errors))
}
fn query(rows: &[Value], args: &[String]) -> Result<String> {
    let id = |r: &Value| -> Result<String> {
        match &r["id"] {
            Value::String(s) => Ok(s.clone()),
            Value::Number(n) => Ok(n.to_string()),
            _ => bail!("Missing alarm ID"),
        }
    };
    match args {
        [cmd] if cmd == "ids" => Ok(rows.iter().map(id).collect::<Result<Vec<_>>>()?.join("\n")),
        [cmd, label] => {
            let row = rows.iter().find(|r| r["label"] == *label);
            match cmd.as_str() {
                "find" => Ok(row.map(id).transpose()?.unwrap_or_default()),
                "id" => id(row.context("Alarm missing")?),
                "off" => {
                    ensure!(
                        row.is_some_and(|r| r["enabled"] == false),
                        "Alarm missing or still enabled"
                    );
                    Ok(String::new())
                }
                _ => bail!("Unknown alarm query"),
            }
        }
        _ => bail!("Expected ids, find LABEL, id LABEL or off LABEL"),
    }
}
fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.first().is_some_and(|s| s == "suite") {
        let mut total = 0;
        let mut failures = 0;
        for file in &args[1..] {
            let (n, f) = suite(&fs::read_to_string(file)?)?;
            total += n;
            failures += f;
        }
        println!("instrumented tests: {total}, failures: {failures}");
        ensure!(
            total > 0 && failures == 0,
            "Instrumented tests did not pass"
        );
    } else {
        let rows: Vec<Value> = serde_json::from_reader(io::stdin())?;
        let answer = query(&rows, &args)?;
        if !answer.is_empty() {
            println!("{answer}");
        }
    }
    Ok(())
}
#[test]
fn checks() {
    assert_eq!(
        suite(r#"<testsuite errors="1" failures="2" tests="5"/>"#).unwrap(),
        (5, 3)
    );
    assert!(suite("<wrong/>").is_err());
    let rows = [
        serde_json::json!({"id":"abc","label":"x","enabled":false}),
        serde_json::json!({"id":42,"label":"y","enabled":true}),
    ];
    let run = |cmd: &str| {
        query(
            &rows,
            &cmd.split_whitespace().map(String::from).collect::<Vec<_>>(),
        )
    };
    assert_eq!(run("ids").unwrap(), "abc\n42");
    assert_eq!(run("find missing").unwrap(), "");
    assert!(run("id missing").is_err());
    assert_eq!(run("id y").unwrap(), "42");
    assert!(run("off x").is_ok());
    assert!(run("off y").is_err());
}
