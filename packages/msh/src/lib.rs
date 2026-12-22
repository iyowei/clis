#![forbid(unsafe_code)]

//! Pure-Rust 3D mesh repair, manifold/wall audit, BVH SDF & scan metrology CLI.

pub mod cache;
pub mod cli;
pub mod i18n;
pub mod io_util;
pub mod kernels;
pub mod serve;
