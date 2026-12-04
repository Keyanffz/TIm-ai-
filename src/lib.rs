pub mod agents;
pub mod audit;
pub mod cli;
pub mod config;
pub mod contract;
pub mod error;
pub mod events;
pub mod flow;
pub mod gitutil;
pub mod migrations;
pub mod paths;
pub mod runner;
pub mod schema;
pub mod skills;
pub mod team;
#[cfg(test)]
pub mod testutil;
pub mod ui;
pub mod vault;
pub mod vaultcheck;

/// Pesan untuk Key di stdout (sama dengan `flow.say` versi Python).
/// Pipa yang sudah ditutup (misalnya `| head`) diabaikan, bukan panic.
pub fn say(msg: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stdout(), "{msg}");
}
