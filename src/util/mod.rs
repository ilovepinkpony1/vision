//! Small helpers that each part of `vision` uses: time, files, ids, processes, the log, git,
//! base64, and the folders of mise.

pub mod base64;
pub mod fs;
pub mod git;
pub mod ids;
pub mod log;
pub mod mise;
pub mod process;
pub mod regex;
pub mod time;
// The build script includes this file, and the library only tests it.
#[cfg(test)]
mod version;
