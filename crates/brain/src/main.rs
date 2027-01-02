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
mod filters_cmd;
mod floor_cmd;
mod gaps;
mod held_watch;
mod hook;
mod hours_bridge;
mod hours_cmd;
mod hours_lines;
mod import;
mod inbox;
mod launch;
mod mcp;
mod meetings;
mod memory_trim;
mod misses;
mod money_cmd;
mod names;
mod names_inputs;
mod names_seen;
mod offer;
mod open;
mod people;
mod plugin;
mod post_write;
mod prompt_guard;
mod push;
mod records;
mod remote;
mod room;
mod room_guard;
mod room_watch;
mod runtime;
mod scheduled;
mod sessions;
mod setup;
mod setup_window;
mod share;
mod slips;
#[cfg(feature = "team-sync")]
#[allow(dead_code)] // until Task 11 calls it
mod sync;
#[cfg(feature = "team-sync")]
#[allow(dead_code)] // until Task 11 calls it
mod sync_actor;
#[cfg(feature = "team-sync")]
#[allow(dead_code)] // until Task 11 calls it
mod sync_http;
#[cfg(feature = "team-sync")]
#[allow(dead_code)] // until Task 12 calls it
mod sync_verify;
mod take_over;
mod tutorial;
mod uninstall;
mod usage;
mod wake;
mod work_cmd;
mod zernio;

use std::process::ExitCode;

use brain::{brief, out};

use brain_platform::dirs::Dirs;
use clap::Parser;

fn main() -> ExitCode {
    // First of all, while this is the only thread and no database is open: a hook opens the trace
    // store before any of brain's own, and not through `db`.
    brain_index::db::install_system_calls();
    // Before the guard, which looks at the folder it names, and the hook, which reads that folder as
    // soon as it is taken. It only reads the arguments and sets a variable.
    runtime::home_from_args();
    // Before a hook too: its exit of 0 would hide the refusal.
    if cfg!(debug_assertions)
        && let Err(e) = brain_platform::throwaway::check()
    {
        eprintln!("brain: {e:#}");
        return ExitCode::from(1);
    }
    // A hook, the call recorder's questions about people and a guard's about names are taken
    // before anything that could exit another way or load a model.
    let mut args = std::env::args_os().skip(1);
    match args.next() {
        Some(a) if a == "hook" => {
            return hook::main(args.collect());
        }
        Some(a) if a == "people" => return people::main(args.collect()),
        Some(a) if a == "names" => return names::main(args.collect()),
        _ => {}
    }
    let result = Dirs::resolve().and_then(|dirs| {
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
