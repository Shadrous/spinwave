//! Spinwave's sign-in window, in a process of its own: the app starts it, reads
//! the cookie header it prints once, and never loads a web view itself. The
//! window and its rules are in `../sign_in.rs`.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[allow(dead_code, unused_imports)]
#[path = "../auth/mod.rs"]
mod auth;
#[allow(dead_code, unused_imports)]
#[path = "../legal.rs"]
mod legal;
#[allow(dead_code, unused_imports)]
#[path = "../premium_gate.rs"]
mod premium_gate;
#[path = "../sign_in.rs"]
mod sign_in;

fn main() {
    std::process::exit(sign_in::run());
}
