use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use emberreach_server::{Server, ServerConfig};

/// How often the server polls the network between simulation ticks.
const POLL: Duration = Duration::from_millis(10);

const USAGE: &str = "\
emberreach_server - the Emberreach game server

USAGE:
    emberreach_server [--config FILE]

OPTIONS:
    --config FILE    Settings file (default server.toml; defaults are used if it's missing)
    -h, --help       Show this help

Set RUST_LOG=debug for more logging.";

fn parse_args() -> Result<ServerConfig, String> {
    let mut path = std::path::PathBuf::from("server.toml");
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--config" => path = args.next().ok_or("--config needs a file")?.into(),
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument {other}\n\n{USAGE}")),
        }
    }
    ServerConfig::load(&path)
}

fn main() -> ExitCode {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let config = match parse_args() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let mut server = match Server::new(config.clone()) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Couldn't start the server: {e}");
            return ExitCode::FAILURE;
        }
    };
    log::info!(
        "Emberreach server listening on {} (UDP game, TCP login; max {} players)",
        server.local_addr(),
        config.max_players
    );
    log::info!(
        "login certificate fingerprint: {}",
        emberreach_shared::login::fingerprint_hex(&server.fingerprint())
    );

    let running = Arc::new(AtomicBool::new(true));
    {
        let running = running.clone();
        if let Err(e) = ctrlc::set_handler(move || running.store(false, Ordering::SeqCst)) {
            log::warn!("couldn't install Ctrl+C handler: {e}");
        }
    }

    let mut last = Instant::now();
    while running.load(Ordering::SeqCst) {
        let now = Instant::now();
        server.update(now - last);
        last = now;
        std::thread::sleep(POLL);
    }
    log::info!("shutting down");
    server.shutdown();
    ExitCode::SUCCESS
}
