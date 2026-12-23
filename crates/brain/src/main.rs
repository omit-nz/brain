//! `brain`: exit 0 when it worked, 1 on an error, 2 on a usage mistake.

mod asks;
mod callers;
mod calls;
mod capture;
mod cli;
mod clients_cmd;
mod codex_agents;
mod config;
mod connect;
mod daemon;
mod extension;
mod floor_cmd;
mod gaps;
mod held_watch;
mod hook;
mod hours_bridge;
mod hours_cmd;
mod hours_lines;
mod import;
mod inbox;
mod mcp;
mod meetings;
mod memory_trim;
mod misses;
mod offer;
mod open;
mod people;
mod plugin;
mod post_write;
mod push;
mod room;
mod room_guard;
mod room_watch;
mod runtime;
mod scheduled;
mod sessions;
mod setup;
mod share;
mod slips;
#[cfg(feature = "team-sync")]
mod sync;
#[cfg(feature = "team-sync")]
#[allow(dead_code)] // `actor_of` until the sync pass calls it
mod sync_actor;
#[cfg(feature = "team-sync")]
mod sync_asks;
#[cfg(feature = "team-sync")]
mod sync_http;
#[cfg(feature = "team-sync")]
mod sync_kit;
#[cfg(feature = "team-sync")]
mod sync_run;
#[cfg(feature = "team-sync")]
#[allow(dead_code)] // until Task 12 calls it
mod sync_verify;
mod tutorial;
mod usage;

use std::process::ExitCode;

use brain::{brief, out, update};

use brain_platform::dirs::Dirs;
use clap::Parser;

/// Runs the app bundle's brain in place of the root one, which the keychain does not answer. An
/// update stays here, so it can replace a bundle that does not start for any reason.
/// Returns when this is the brain to run.
fn hand_over(dirs: &Dirs) {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "update") {
        return;
    }
    if let Some(program) = update::bundle_beside(&dirs.bin, cli::today_utc()) {
        let e = brain_platform::process::replace(&program, &args);
        // All but the team keys work from here too.
        eprintln!(
            "{}",
            out::terminal(&format!("starting {}: {e}", program.display()))
        );
    }
}

fn main() -> ExitCode {
    // First of all, while this is the only thread and no database is open: a hook opens the trace
    // store before any of brain's own, and not through `db`.
    brain_index::db::install_system_calls();
    // A hook, and the call recorder's questions about people, are taken before anything that
    // could exit another way or load a model.
    let mut args = std::env::args_os().skip(1);
    match args.next() {
        Some(a) if a == "hook" => {
            return hook::main(args.collect());
        }
        Some(a) if a == "people" => return people::main(args.collect()),
        _ => {}
    }
    let result = Dirs::resolve().and_then(|dirs| {
        hand_over(&dirs);
        runtime::prepare(&dirs);
        // An extension takes its own arguments, so it is looked for before they are parsed.
        let mut args = std::env::args_os().skip(1);
        if let Some(name) = args.next().and_then(|a| a.into_string().ok())
            && let Some(program) = extension::find(&dirs, &name)
        {
            return extension::run(&dirs, &name, program, args.collect());
        }
        cli::run(cli::Cli::parse(), &dirs)
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{}", out::terminal(&format!("brain: {e:#}")));
            ExitCode::from(1)
        }
    }
}
