//! Plugins: a manifest that says what a plugin adds, and a sandboxed Luau script that does it.
//! This crate runs one; what Rufin offers a plugin and where its additions show is
//! `rufin-core`'s.

mod fields;
mod instance;
mod manifest;
mod tags;

pub use fields::{Choice, Field, FieldKind, When, parse as parse_fields};
pub use instance::{Calls, Handed, Instance, Limits};
pub use manifest::{
    Access, Glance, LEVEL, Linked, Manifest, Named, Place, PluginId, RowAction, RowKind, SignIn,
    SiteLink, Timer, TimerWhen,
};
pub use tags::{known_tags, tag_name, tag_order};

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum Error {
    #[error("its manifest is not valid: {0}")]
    Manifest(String),
    #[error("it needs a newer Rufin (level {level})")]
    NeedsNewerRufin { level: u32 },
    #[error("{0}")]
    Script(String),
    #[error("it ran too long")]
    TooLong,
    #[error("it used too much memory")]
    TooMuchMemory,
    #[error("it has no function {0}")]
    NoFunction(String),
}
