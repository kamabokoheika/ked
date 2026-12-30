//! ked (Kamaboko Editor) - ultra-light, zero-dependency, pure-text line editor.
//!
//! - `core`: pure editing engine. No I/O, no OS access, `std` only.
//! - `wasm`: FFI exports for `wasm32-unknown-unknown` (JS / Java hosts).

pub mod core;

#[cfg(target_arch = "wasm32")]
pub mod wasm;
