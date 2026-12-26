//! The system Recycle Bin.

use std::path::Path;

/// Moves `path` there (`trash`: Windows, macOS, the freedesktop trash).
pub fn to_recycle_bin(path: &Path) -> Result<(), String> {
    trash::delete(path).map_err(|e| e.to_string())
}
