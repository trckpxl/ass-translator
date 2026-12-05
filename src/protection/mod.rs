//! Protection of ASS formatting so it survives machine translation.

pub mod ass_tags;

pub use ass_tags::{protect, unprotect, ProtectError, Protected};

/// Delimits a placeholder in text sent to the translation provider.
pub const PLACEHOLDER_START: char = '\u{E000}';
/// Closes a placeholder in text sent to the translation provider.
pub const PLACEHOLDER_END: char = '\u{E001}';
