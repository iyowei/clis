//! Thin re-export of `clis_rs_core::io_util` (single source of truth across `msh` and `mech`).

pub use clis_rs_core::io_util::{
    ensure_private_dir, read_bounded_bytes, read_bounded_bytes_nofollow, read_bounded_utf8,
    strip_windows_verbatim, write_file_atomic, write_private_atomic,
};
