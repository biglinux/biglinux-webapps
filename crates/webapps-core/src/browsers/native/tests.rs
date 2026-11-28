use std::{fs, os::unix::fs::symlink, path::PathBuf};

use super::*;

struct SearchPath {
    directory: tempfile::TempDir,
}

impl SearchPath {
    fn new() -> Self {
        Self {
            directory: tempfile::tempdir().unwrap(),
        }
    }

    fn program(&self, name: &str, mode: u32) -> PathBuf {
        let path = self.directory.path().join(name);
        fs::write(&path, "#!/bin/sh\nexit 1\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        path
    }

    fn find(&self, browser: &BrowserDef) -> Option<String> {
        native_browser_path_in(browser, Some(self.directory.path().as_os_str()))
    }
}

fn definition(paths: Vec<String>) -> BrowserDef {
    let mut definition = crate::browsers::find_def("brave").unwrap().clone();
    definition.native_paths = paths;
    definition.desktop_aliases.clear();
    definition
}

#[test]
fn path_shims_do_not_prove_a_registered_browser_is_installed() {
    let search = SearchPath::new();
    let wrapper = search.program("browser-tweaks-chromium-base", 0o755);
    symlink(wrapper, search.directory.path().join("brave-beta")).unwrap();
    let browser = definition(vec!["/missing/bin/brave-beta".into()]);
    assert!(search.find(&browser).is_none());
}

#[test]
fn internal_binary_basename_does_not_select_another_channel() {
    let search = SearchPath::new();
    search.program("google-chrome", 0o755);
    let browser = definition(vec!["/missing/chrome-beta/google-chrome".into()]);
    assert!(search.find(&browser).is_none());
}

#[test]
fn installed_alternative_wins_over_a_path_shim() {
    let search = SearchPath::new();
    search.program("brave", 0o755);
    let installed = search.program("actual-brave", 0o755);
    let browser = definition(vec![
        "/missing/bin/brave".into(),
        installed.display().to_string(),
    ]);
    assert_eq!(search.find(&browser).as_deref(), installed.to_str());
}

#[test]
fn explicit_command_names_support_custom_installations() {
    let search = SearchPath::new();
    let installed = search.program("custom-browser", 0o755);
    assert_eq!(
        search
            .find(&definition(vec!["custom-browser".into()]))
            .as_deref(),
        installed.to_str()
    );
}

#[test]
fn directories_and_non_executable_files_are_not_browsers() {
    let search = SearchPath::new();
    let file = search.program("browser", 0o644);
    let browser = definition(vec![
        search.directory.path().display().to_string(),
        file.display().to_string(),
    ]);
    assert!(search.find(&browser).is_none());
}
