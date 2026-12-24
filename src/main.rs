mod attacks;
mod environments;
mod exceptions;
mod results;
mod server;
mod suites;

use std::path::PathBuf;

const USAGE: &str =
    "usage: paisho [socket-name] [--logdir DIR] [--attacks DIR] [--attacker-socket NAME]";

/// Usage: `paisho [socket-name] [--logdir DIR] [--attacks DIR] [--attacker-socket NAME]`,
/// defaulting to `paisho.sock` and `runs`, with only the built-in attacks (see
/// [`attacks::custom`] for what the attacks directory holds) and without the attacker API
/// (see `server::attacker`).
fn main() -> std::io::Result<()> {
    let mut name = None;
    let mut logdir = None;
    let mut attacks_dir = None;
    let mut attacker_name = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--attacks" => match args.next() {
                Some(dir) => attacks_dir = Some(PathBuf::from(dir)),
                None => usage_error("--attacks needs a directory"),
            },
            "--attacker-socket" => match args.next() {
                Some(name) => attacker_name = Some(name),
                None => usage_error("--attacker-socket needs a name"),
            },
            "--logdir" => match args.next() {
                Some(dir) => logdir = Some(PathBuf::from(dir)),
                None => usage_error("--logdir needs a directory"),
            },
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            option if option.starts_with('-') => usage_error(&format!("unknown option {option}")),
            _ if name.is_some() => usage_error(&format!("unexpected argument {arg}")),
            _ => name = Some(arg),
        }
    }
    let name = name.unwrap_or_else(|| server::DEFAULT_SOCKET_NAME.to_string());
    let logdir = logdir.unwrap_or_else(|| server::DEFAULT_LOGDIR.into());
    if attacker_name.as_ref() == Some(&name) {
        usage_error("--attacker-socket needs a name of its own");
    }
    server::run(
        &name,
        logdir,
        attacks_dir.as_deref(),
        attacker_name.as_deref(),
    )
}

/// Exits after printing `message` and the usage.
fn usage_error(message: &str) -> ! {
    eprintln!("{message}\n{USAGE}");
    std::process::exit(2)
}
