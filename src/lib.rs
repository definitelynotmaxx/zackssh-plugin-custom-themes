//! Custom Themes — a ZackSSH plugin for building custom themes.
//!
//! The pure theme model, CSS parser/serializer and TOML exporter live in
//! [`theme`](crate::theme) so they can be unit-tested on the host. The wasm
//! ABI, the sidebar editor and persistence live in `plugin`, which is only
//! compiled for `wasm32-unknown-unknown` (the target the ZackSSH host loads).
#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;

pub mod theme;

#[cfg(target_arch = "wasm32")]
mod plugin;
