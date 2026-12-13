mod adb;
mod http;

use anyhow::Result;
use std::{env, process::ExitCode};

const HELP: &str = include_str!("../help.txt");

fn run() -> Result<ExitCode> {
    let mut args: Vec<String> = env::args().skip(1).collect();
    let adb = args.iter().any(|s| s == "--adb");
    let json = args.iter().any(|s| s == "--json");
    args.retain(|s| s != "--adb" && s != "--json");
    if args.is_empty() || args[0] == "help" || args.iter().any(|s| s == "--help" || s == "-h") {
        print!("{HELP}");
        return Ok(ExitCode::SUCCESS);
    }
    let cmd = args[0].as_str();
    let rest = &args[1..];
    match cmd {
        "list" | "add" | "edit" | "enable" | "disable" | "delete" | "timer" if adb => {
            adb::run(cmd, rest)?
        }
        "list" | "add" | "edit" | "enable" | "disable" | "delete" | "timer" | "phone" => {
            println!("{}", http::run(cmd, rest, json)?)
        }
        "status" | "schema" | "dump" | "next" | "ringing" | "update" | "dismiss" | "snooze"
        | "sync" | "get" | "set" | "log" | "ring" | "token" | "setup" | "backup" | "restore" => {
            adb::run(cmd, rest)?
        }
        _ => {
            eprint!("no command called {cmd}\n\n{HELP}");
            return Ok(ExitCode::from(2));
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    run().unwrap_or_else(|e| {
        eprintln!("{e:#}");
        ExitCode::FAILURE
    })
}
