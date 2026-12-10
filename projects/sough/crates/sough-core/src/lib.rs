//! Sans-IO domain model, parsers, ports and sync engine for Sough.

pub mod engine;
pub mod error;
pub mod feed_parser;
pub mod model;
pub mod nsid;
pub mod opml;
pub mod ports;
pub mod sync;

pub use engine::SoughEngine;
pub use error::{Error, Result};
