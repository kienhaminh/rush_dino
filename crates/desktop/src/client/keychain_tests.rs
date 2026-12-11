use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("rushdino-keys-{name}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn keys_file(&self) -> PathBuf {
        self.0.join("desktop").join(DEVICE_KEYS_FILE_NAME)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Stands in for the OS keychain; counts reads so a test can see it is asked only once.
#[derive(Default)]
struct MemoryStore {
    secrets: Mutex<BTreeMap<String, String>>,
    reads: AtomicUsize,
}

impl SecretStore for MemoryStore {
    fn save_secret(&self, profile_id: &str, secret_hex: &str) -> Result<()> {
        self.secrets
            .lock()
            .unwrap()
            .insert(profile_id.to_owned(), secret_hex.to_owned());
        Ok(())
    }

    fn load_secret(&self, profile_id: &str) -> Result<Option<String>> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        Ok(self.secrets.lock().unwrap().get(profile_id).cloned())
    }

    fn delete_secret(&self, profile_id: &str) -> Result<()> {
        self.secrets.lock().unwrap().remove(profile_id);
        Ok(())
    }
}

#[test]
fn file_store_saves_loads_and_deletes_by_profile() {
    let tmp = TempDir::new("round-trip");
    let store = FileSecretStore::new(tmp.keys_file(), None);

    assert_eq!(store.load_secret("srv_a").unwrap(), None);
    store.save_secret("srv_a", "ed25519:dev_1:aa").unwrap();
    store.save_secret("srv_b", "bb").unwrap();
    store.save_secret("srv_a", "ed25519:dev_2:cc").unwrap();

    let reopened = FileSecretStore::new(tmp.keys_file(), None);
    assert_eq!(
        reopened.load_secret("srv_a").unwrap().as_deref(),
        Some("ed25519:dev_2:cc")
    );
    assert_eq!(
        reopened.load_secret("srv_b").unwrap().as_deref(),
        Some("bb")
    );

    reopened.delete_secret("srv_a").unwrap();
    reopened.delete_secret("srv_missing").unwrap();
    assert_eq!(reopened.load_secret("srv_a").unwrap(), None);
    assert_eq!(
        reopened.load_secret("srv_b").unwrap().as_deref(),
        Some("bb")
    );
    assert!(!tmp.keys_file().with_extension("json.tmp").exists());
}

#[cfg(unix)]
#[test]
fn file_store_is_readable_only_by_its_owner() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new("mode");
    let store = FileSecretStore::new(tmp.keys_file(), None);
    store.save_secret("srv_a", "aa").unwrap();

    let mode = fs::metadata(tmp.keys_file()).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn file_store_copies_a_key_from_the_earlier_store_once() {
    let tmp = TempDir::new("copy");
    let earlier = Arc::new(MemoryStore::default());
    earlier.save_secret("srv_a", "ed25519:dev_1:aa").unwrap();
    let store = FileSecretStore::new(tmp.keys_file(), Some(earlier.clone()));

    for _ in 0..3 {
        assert_eq!(
            store.load_secret("srv_a").unwrap().as_deref(),
            Some("ed25519:dev_1:aa")
        );
    }
    assert_eq!(earlier.reads.load(Ordering::Relaxed), 1);

    let file_only = FileSecretStore::new(tmp.keys_file(), None);
    assert_eq!(
        file_only.load_secret("srv_a").unwrap().as_deref(),
        Some("ed25519:dev_1:aa")
    );

    assert_eq!(store.load_secret("srv_none").unwrap(), None);
    store.delete_secret("srv_a").unwrap();
    assert_eq!(
        earlier
            .secrets
            .lock()
            .unwrap()
            .get("srv_a")
            .map(String::as_str),
        Some("ed25519:dev_1:aa"),
        "deleting in the file store leaves the earlier store alone"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn default_store_uses_existing_local_file_without_fallback() {
    let tmp = TempDir::new("default");
    let path = tmp.keys_file();
    let servers_path = path.with_file_name("servers.json");
    let store = secret_store_for_path(servers_path.clone());
    store.save_secret("a", "saved").unwrap();
    assert!(path.is_file());
    let store = secret_store_for_path(servers_path);
    assert_eq!(store.load_secret("a").unwrap().as_deref(), Some("saved"));
    assert_eq!(store.load_secret("missing").unwrap(), None);
    store.delete_secret("a").unwrap();
    assert_eq!(store.load_secret("a").unwrap(), None);
}

#[cfg(target_os = "macos")]
#[test]
fn separate_store_instances_keep_concurrent_writes() {
    let tmp = TempDir::new("concurrent");
    let path = tmp.keys_file();
    let mut threads = Vec::new();
    for i in 0..16 {
        let path = path.clone();
        threads.push(std::thread::spawn(move || {
            let store = FileSecretStore::new(path, None);
            store
                .save_secret(&format!("profile-{i}"), &format!("secret-{i}"))
                .unwrap();
        }));
    }
    for thread in threads {
        thread.join().unwrap();
    }
    let store = FileSecretStore::new(path, None);
    for i in 0..16 {
        assert_eq!(
            store.load_secret(&format!("profile-{i}")).unwrap(),
            Some(format!("secret-{i}"))
        );
    }
}

#[cfg(target_os = "macos")]
#[test]
fn existing_credential_file_is_secured_before_use() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new("existing-permissions");
    let path = tmp.keys_file();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, r#"{"a":"old"}"#).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    let store = secret_store_for_path(path.with_file_name("servers.json"));
    assert_eq!(store.load_secret("a").unwrap().as_deref(), Some("old"));
    assert_eq!(
        fs::metadata(path).unwrap().permissions().mode() & 0o777,
        0o600
    );
}
