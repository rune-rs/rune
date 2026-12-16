//! Helper to generate documentation from a context.

#[cfg(feature = "cli")]
mod error;
#[cfg(feature = "cli")]
pub(crate) use self::error::{Error, Message, Result};

#[cfg(feature = "cli")]
mod context;
#[cfg(feature = "cli")]
pub(crate) use self::context::{Context, Function, Kind, Meta, Signature};

#[cfg(feature = "cli")]
mod artifacts;
#[cfg(feature = "cli")]
pub(crate) use self::artifacts::{Artifacts, TestKind, TestParams};

#[cfg(feature = "cli")]
mod templating;

#[cfg(feature = "cli")]
mod build;
#[cfg(feature = "cli")]
pub(crate) use self::build::build;
#[cfg(all(test, not(miri), feature = "cli"))]
pub(crate) use self::build::ItemKind;

#[cfg(feature = "cli")]
mod link;
#[cfg(all(test, not(miri), feature = "cli"))]
pub(crate) use self::link::{resolve as resolve_link, Link};

#[cfg(feature = "languageserver")]
mod visitor;
#[cfg(feature = "languageserver")]
pub(crate) use self::visitor::{Visitor, VisitorData};

#[cfg(feature = "cli")]
pub(crate) mod markdown;
