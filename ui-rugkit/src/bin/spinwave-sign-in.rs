//! Spinwave's sign-in window, in a process of its own: the app starts it, reads
//! the cookie header it prints once, and never loads a web view itself. The
//! window and its rules are the Qt app's (`../../../src/sign_in.rs`).

#[allow(dead_code, unused_imports)]
#[rustfmt::skip] // shared files keep the Qt app's formatting
#[path = "../../../src/auth/mod.rs"]
mod auth;
#[allow(dead_code, unused_imports)]
#[rustfmt::skip]
#[path = "../../../src/legal.rs"]
mod legal;
#[allow(dead_code, unused_imports)]
#[rustfmt::skip]
#[path = "../../../src/premium_gate.rs"]
mod premium_gate;
#[rustfmt::skip]
#[path = "../../../src/sign_in.rs"]
mod sign_in;

fn main() {
    std::process::exit(sign_in::run());
}
