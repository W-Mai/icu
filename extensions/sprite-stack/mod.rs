//! OBJ slicing, MIRX sprite assets, and their viewer and command-line integrations.

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod cli;
pub(crate) mod codec;
pub(crate) mod viewer;
