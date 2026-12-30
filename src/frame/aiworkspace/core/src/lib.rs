//! aiworkspace-core: pure logic of the AI Workspace kernel.
//!
//! No tokio, filesystem, SQLite, network, clock or randomness — callers inject
//! them — so the same code runs in the backend and (as WASM) in the browser replica.

pub mod access;
pub mod anchor;
pub mod body;
pub mod canonical;
pub mod error;
pub mod filter;
pub mod freshness;
pub mod id;
pub mod markdown;
pub mod materialize;
pub mod meta;
pub mod model;
pub mod naming;
pub mod order_key;
pub mod params;
pub mod path;
pub mod plan;
pub mod plan_richtext;
pub mod plan_table;
pub mod read;
pub mod reldate;
pub mod replica;
pub mod richtext;
pub mod search;
pub mod sqlauth;
pub mod sqlfn;
pub mod sqlview;
pub mod tableview;
pub mod commands;
pub mod standard;
pub mod testkit;
pub mod theme;
pub mod tree;
pub mod types;
pub mod uimacro;
pub mod value;
pub mod wish;

pub use error::{Code, Deny, WsError, WsResult};
