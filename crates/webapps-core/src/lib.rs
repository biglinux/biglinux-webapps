//! Core domain layer for BigLinux WebApps: browser catalog, app config,
//! desktop integration, data models, and HTML templates shared by the
//! manager, viewer, and exec binaries.

pub mod browsers;
pub mod config;
pub mod desktop;
pub mod i18n;
pub mod models;
pub mod subprocess;
pub mod templates;
pub mod window_geometry;

pub mod storage;
