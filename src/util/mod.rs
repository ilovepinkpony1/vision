//! Small helpers that each part of `vision` uses: time, files, ids, processes, the log, git, and
//! base64.

pub mod base64;
pub mod fs;
pub mod git;
pub mod ids;
pub mod log;
pub mod process;
pub mod regex;
pub mod time;
// The build script includes this file, and the library only tests it.
#[cfg(test)]
mod version;
