//! Saved size of a top-level window, shared by the manager and the viewer.

use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};

/// Sides outside this range come from a damaged file, not from a window.
const SIDE_RANGE: std::ops::RangeInclusive<i32> = 200..=16384;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub width: i32,
    pub height: i32,
    #[serde(default)]
    pub maximized: bool,
}

impl WindowGeometry {
    /// The saved geometry, or `None` when there is none or it cannot be used; a
    /// damaged file is reported in the log.
    pub fn load(path: &Path) -> Option<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
            Err(error) => {
                log::warn!("Cannot read {}: {error}", path.display());
                return None;
            }
        };
        match serde_json::from_str::<Self>(&text) {
            Ok(geometry)
                if SIDE_RANGE.contains(&geometry.width)
                    && SIDE_RANGE.contains(&geometry.height) =>
            {
                Some(geometry)
            }
            Ok(geometry) => {
                log::warn!(
                    "Ignoring {}: size {geometry:?} out of range",
                    path.display()
                );
                None
            }
            Err(error) => {
                log::warn!("Ignoring {}: {error}", path.display());
                None
            }
        }
    }

    /// # Errors
    /// Fails when the file cannot be replaced.
    pub fn save(&self, path: &Path) -> Result<()> {
        crate::storage::replace_state(path, &serde_json::to_vec(self)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_geometry_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("window.json");
        let geometry = WindowGeometry {
            width: 900,
            height: 700,
            maximized: true,
        };
        geometry.save(&path).unwrap();
        assert_eq!(WindowGeometry::load(&path), Some(geometry));
    }

    #[test]
    fn unusable_geometry_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("window.json");
        assert_eq!(WindowGeometry::load(&path), None);
        for text in [
            "{\"width\": 900, \"height\": 70",
            "{\"width\": -1, \"height\": 700}",
            "{\"width\": 4294967296, \"height\": 700}",
            "{\"width\": 900, \"height\": 99999}",
        ] {
            std::fs::write(&path, text).unwrap();
            assert_eq!(WindowGeometry::load(&path), None, "{text}");
        }
    }

    #[test]
    fn files_without_maximized_still_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("window.json");
        std::fs::write(&path, "{\"width\": 640, \"height\": 480}").unwrap();
        assert_eq!(
            WindowGeometry::load(&path).map(|geometry| geometry.maximized),
            Some(false)
        );
    }
}
