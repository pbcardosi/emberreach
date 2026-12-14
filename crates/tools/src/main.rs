//! Command-line helpers for working on Emberreach: checking content, and
//! load testing a server with bots.

mod bots;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;

use emberreach_shared::data::GameData;
use emberreach_shared::map::{MapSpec, TileMap};
use emberreach_shared::nodes::place_nodes;

const USAGE: &str = "\
emberreach_tools - helpers for Emberreach content

USAGE:
    emberreach_tools validate [DIR]    Check the data files in DIR (default assets/data)
    emberreach_tools bots [OPTIONS]    Log in wandering bots, for load testing

BOT OPTIONS:
    --server ADDR     Server to load (default 127.0.0.1:5150)
    --count N         How many bots (default 100)
    --seconds N       How long they wander once logged in (default 120)
    --crowd TILES     Keep every bot within TILES of town (worst case)
    --parallel N      Logins at once (default 8)

The server must allow that many players and new accounts from one address;
see loadtest.toml.";

fn validate(dir: PathBuf) -> ExitCode {
    match GameData::load_dir(&dir) {
        Ok(data) => {
            let nodes = place_nodes(&TileMap::generate(MapSpec::STARTER));
            let missing: Vec<_> = nodes
                .values()
                .filter(|id| data.resource(id).is_none())
                .collect();
            if let Some(id) = missing.first() {
                eprintln!("The starter island places {id}, which isn't in resources.ron.");
                return ExitCode::FAILURE;
            }
            println!(
                "{}: {} items, {} resources, {} recipes, {} shops, {} creatures, {} quests and {} dialogues are valid ({} nodes on the starter island).",
                dir.display(),
                data.items.len(),
                data.resources.len(),
                data.recipes.len(),
                data.shops.len(),
                data.creatures.len(),
                data.quests.len(),
                data.dialogues.len(),
                nodes.len()
            );
            ExitCode::SUCCESS
        }
        Err(problems) => {
            eprintln!("{} has problems:\n{problems}", dir.display());
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["validate"] => validate(PathBuf::from("assets/data")),
        ["validate", dir] => validate(PathBuf::from(dir)),
        ["bots", rest @ ..] => match bot_options(rest).and_then(bots::run) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}\n\n{USAGE}");
                ExitCode::FAILURE
            }
        },
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn bot_options(args: &[&str]) -> Result<bots::Options, String> {
    let mut opts = bots::Options {
        server: SocketAddr::from(([127, 0, 0, 1], emberreach_shared::DEFAULT_PORT)),
        count: 100,
        seconds: 120,
        crowd: None,
        parallel: 8,
    };
    let mut it = args.iter();
    while let Some(&flag) = it.next() {
        let value = it.next().ok_or_else(|| format!("{flag} needs a value"))?;
        let bad = |_| format!("{flag}: can't read {value:?}");
        match flag {
            "--server" => {
                opts.server = value
                    .parse()
                    .map_err(|_| format!("{flag}: can't read {value:?}"))?
            }
            "--count" => opts.count = value.parse().map_err(bad)?,
            "--seconds" => opts.seconds = value.parse().map_err(bad)?,
            "--crowd" => opts.crowd = Some(value.parse().map_err(bad)?),
            "--parallel" => opts.parallel = value.parse().map_err(bad)?,
            _ => return Err(format!("unknown option {flag}")),
        }
    }
    Ok(opts)
}
