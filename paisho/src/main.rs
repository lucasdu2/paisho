mod attacks;
mod environments;
mod exceptions;
mod results;
mod server;
mod suites;

use std::path::PathBuf;

const USAGE: &str = "usage: paisho [socket-name] [logdir] [--attacks DIR]";

/// Usage: `paisho [socket-name] [logdir] [--attacks DIR]`, defaulting to `paisho.sock`
/// and `runs`, with only the built-in attacks (see [`attacks::custom`] for what the attacks
/// directory holds).
fn main() -> std::io::Result<()> {
    let mut positional = Vec::new();
    let mut attacks_dir = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--attacks" => match args.next() {
                Some(dir) => attacks_dir = Some(PathBuf::from(dir)),
                None => usage_error("--attacks needs a directory"),
            },
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            option if option.starts_with('-') => usage_error(&format!("unknown option {option}")),
            _ if positional.len() == 2 => usage_error(&format!("unexpected argument {arg}")),
            _ => positional.push(arg),
        }
    }
    let mut positional = positional.into_iter();
    let name = positional
        .next()
        .unwrap_or_else(|| server::DEFAULT_SOCKET_NAME.to_string());
    let logdir = positional
        .next()
        .unwrap_or_else(|| server::DEFAULT_LOGDIR.to_string());
    server::run(&name, logdir.into(), attacks_dir.as_deref())
}

/// Exits after printing `message` and the usage.
fn usage_error(message: &str) -> ! {
    eprintln!("{message}\n{USAGE}");
    std::process::exit(2)
}
