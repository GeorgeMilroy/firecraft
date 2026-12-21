//! The JSON reader of the answers this crate reads: a page of the project listing, a project, a
//! probe's answer and Google's error answer. It is `firecraft_model::json`, re-exported so that
//! every caller here keeps its path; its limits, its refusals and its tests live there.

pub use firecraft_model::json::*;
