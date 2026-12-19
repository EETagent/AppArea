#![deny(unsafe_op_in_unsafe_fn)]
#![warn(clippy::all, clippy::pedantic)]
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::struct_excessive_bools,
    clippy::module_name_repetitions,
    clippy::too_many_lines,
    clippy::missing_errors_doc,
    clippy::doc_markdown,
    clippy::pub_underscore_fields,
    clippy::similar_names,
    clippy::many_single_char_names,
    clippy::trivially_copy_pass_by_ref,
    clippy::field_reassign_with_default,
    clippy::chunks_exact_to_as_chunks
)]

pub mod app;
pub mod audio;
pub mod cache;
pub mod config;
pub mod engine;
pub mod input;
pub mod platform;
pub mod renderer;
pub mod ui;
