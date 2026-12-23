//! A My Space of its own for a native test: real files in a temporary RushDino home, so the
//! page under test reads and saves as it does in the app, and the user's own files stay out of it.
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};

use rushdino_desktop::client::{ApiClient, profiles::SERVERS_PATH_ENV};
use rushdino_desktop::models::spaces::FolderSpace;

/// Where a native test draws its page, as in the app: files are read off this folder.
pub struct MySpace {
    pub api: Arc<ApiClient>,
    pub root: PathBuf,
}

impl MySpace {
    pub const ID: &str = FolderSpace::PERSONAL_ID;

    /// Links My Space in the temporary home [`in_own_home`] made.
    #[allow(dead_code)] // One of the tests has a server.
    pub fn link() -> Self {
        // Nothing listens there: opening and saving a file needs no server.
        Self::with_server("http://127.0.0.1:1")
    }

    /// The same with the server at `url`.
    pub fn with_server(url: &str) -> Self {
        let api = Arc::new(ApiClient::new(url, &"00".repeat(32)).unwrap());
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(api.personal_space()).unwrap();
        let root = api.local_space_path(Self::ID, "").unwrap();
        runtime.shutdown_background();
        Self { api, root }
    }

    pub fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.root.join(path)).unwrap()
    }
}

/// Runs `test` in a child process whose RushDino home is a temporary folder.
pub fn in_own_home(test: fn()) {
    const CHILD: &str = "RUSHDINO_TEST_IN_OWN_HOME";
    if std::env::var_os(CHILD).is_some() {
        return test();
    }
    let dir = tempfile::tempdir().unwrap();
    let home: &Path = dir.path();
    let status = Command::new(std::env::current_exe().unwrap())
        .args(std::env::args_os().skip(1))
        .env(CHILD, "1")
        .env("RUSHDINO_HOME", home.join("home"))
        .env(SERVERS_PATH_ENV, home.join("app").join("servers.json"))
        .status()
        .unwrap();
    assert!(status.success(), "the test failed: {status}");
}
