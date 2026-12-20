//! End-to-end tests: two engines syncing through a real Lockstep server (requires `node` ≥ 26).
use super::*;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::SystemTime;

const PASSWORD: &str = "test password";

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn vector(name: &str) -> Vec<u8> {
    std::fs::read(repo().join("test-vectors/kdbx").join(name)).unwrap()
}

struct Server {
    child: Child,
    url: String,
    _dir: TempDir,
}
impl Drop for Server {
    fn drop(&mut self) {
        // `node` may be a version-manager shim with the real node as child: kill the whole group.
        let _ = Command::new("kill").arg("-TERM").arg(format!("-{}", self.child.id())).status();
        let _ = self.child.wait();
    }
}

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("lockstep-{tag}-{}-{}", std::process::id(), rand_suffix()));
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn rand_suffix() -> u128 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos()
}

fn start_server() -> Server {
    let dir = TempDir::new("server");
    let mut h = Command::new("node")
        .arg(repo().join("server/src/hash-password.ts"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    h.stdin.take().unwrap().write_all(PASSWORD.as_bytes()).unwrap();
    let hash = String::from_utf8(h.wait_with_output().unwrap().stdout).unwrap().trim().to_string();
    let mut child = Command::new("node")
        .arg(repo().join("server/src/main.ts"))
        .env("LOCKSTEP_DATA_DIR", &dir.0)
        .env("LOCKSTEP_PASSWORD_HASH", hash)
        .env("PORT", "0")
        .env("HOST", "127.0.0.1")
        .process_group(0)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let port = loop {
        let line = lines.next().unwrap().unwrap();
        if let Some(p) = line.strip_prefix("Lockstep server listening on port ") {
            break p.trim().to_string();
        }
    };
    std::thread::spawn(move || for _ in lines {});
    Server { child, url: format!("http://127.0.0.1:{port}"), _dir: dir }
}

struct Client {
    engine: Engine,
    folder: PathBuf,
    notes: Arc<Mutex<Vec<String>>>,
    _dir: TempDir,
}

impl Client {
    fn new(server: &Server, device: &str) -> Client {
        // SAFETY: tests only read this variable; set before any thread uses the keyring.
        unsafe { std::env::set_var("LOCKSTEP_NO_KEYRING", "1") };
        let dir = TempDir::new(device);
        let dirs = Dirs { config: dir.0.join("config"), data: dir.0.join("data") };
        let folder = dir.0.join("Lockstep");
        let cfg = Config { server_url: server.url.clone(), device_name: device.into(), folder: folder.clone(), ca_cert: None, paused: false };
        cfg.save(&dirs).unwrap();
        let tok = Api::new(&server.url, None, None).unwrap().login(PASSWORD, device).unwrap();
        token::store(&dirs, &server.url, &tok).unwrap();
        let notes = Arc::new(Mutex::new(Vec::new()));
        let n2 = notes.clone();
        let (tx, rx) = mpsc::channel();
        let mut engine = Engine::new(
            dirs,
            new_status(),
            Box::new(|| {}),
            Box::new(move |s, b| n2.lock().unwrap().push(format!("{s}: {b}"))),
            tx,
            rx,
        );
        engine.reload();
        assert!(engine.api.is_some(), "engine not configured: {}", engine.status.lock().unwrap().message);
        Client { engine, folder, notes, _dir: dir }
    }

    fn sync(&mut self) {
        let mut outcome = None;
        for _ in 0..4 {
            match self.engine.pass() {
                Ok(o) if o.retry => continue,
                Ok(o) => {
                    outcome = Some(o);
                    break;
                }
                Err(PassError::Api(e)) => panic!("pass failed: {e}"),
                Err(PassError::Other(e)) => panic!("pass failed: {e}"),
            }
        }
        assert!(outcome.is_some(), "pass kept retrying");
    }

    /// Writes a file with an mtime in the past so it counts as stable.
    fn write(&self, name: &str, data: &[u8]) {
        write_old(&self.folder.join(name), data);
    }

    fn read(&self, name: &str) -> Option<Vec<u8>> {
        std::fs::read(self.folder.join(name)).ok()
    }

    fn files(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(&self.folder).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        v.sort();
        v
    }

    fn backups(&self, name: &str) -> usize {
        std::fs::read_dir(self.engine.dirs.data.join("backups").join(name)).map(|d| d.count()).unwrap_or(0)
    }

    fn remote(&self) -> BTreeMap<String, RemoteFile> {
        self.engine.api.as_ref().unwrap().list().unwrap().into_iter().map(|f| (f.name.clone(), f)).collect()
    }
}

fn write_old(path: &Path, data: &[u8]) {
    let mut f = std::fs::File::create(path).unwrap();
    f.write_all(data).unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(10)).unwrap();
}

#[test]
fn two_devices_end_to_end() {
    let server = start_server();
    let mut a = Client::new(&server, "laptop");
    let mut b = Client::new(&server, "phone");
    let v4 = vector("valid-kdbx4.kdbx");
    let v3 = vector("valid-kdbx3.kdbx");

    // 1. new file on A reaches B
    a.write("db.kdbx", &v4);
    a.sync();
    assert_eq!(a.remote()["db.kdbx"].modified_by, "laptop");
    b.sync();
    assert_eq!(b.read("db.kdbx").unwrap(), v4);

    // 2. change on B reaches A; A keeps a local backup of what it replaced
    b.write("db.kdbx", &v3);
    b.sync();
    a.sync();
    assert_eq!(a.read("db.kdbx").unwrap(), v3);
    assert_eq!(a.backups("db.kdbx"), 1);

    // 3. a damaged database is never uploaded, and the other device keeps its healthy copy
    a.write("db.kdbx", &vector("kdbx4-truncated-half.kdbx"));
    a.sync();
    assert!(a.engine.file_errors.contains_key("db.kdbx"));
    assert!(a.notes.lock().unwrap().iter().any(|n| n.contains("damaged")));
    assert_eq!(a.remote()["db.kdbx"].sha256.as_deref(), Some(crate::api::sha256_hex(&v3).as_str()));
    b.sync();
    assert_eq!(b.read("db.kdbx").unwrap(), v3);

    // ...and once the server has a newer healthy version, the damaged local copy is replaced (and backed up)
    b.write("db.kdbx", &v4);
    b.sync();
    a.sync();
    assert_eq!(a.read("db.kdbx").unwrap(), v4);
    assert!(a.engine.file_errors.is_empty());

    // 4. concurrent edits: nothing is lost, the loser becomes a conflict copy on both devices
    a.write("notes.txt", b"base");
    a.sync();
    b.sync();
    a.write("notes.txt", b"edited on laptop");
    b.write("notes.txt", b"edited on phone");
    a.sync();
    b.sync();
    assert_eq!(b.read("notes.txt").unwrap(), b"edited on laptop");
    let copy = b.files().into_iter().find(|f| f.starts_with("notes (conflict phone ")).expect("conflict copy");
    assert!(copy.ends_with(").txt"));
    assert_eq!(b.read(&copy).unwrap(), b"edited on phone");
    a.sync();
    assert_eq!(a.read(&copy).unwrap(), b"edited on phone");
    assert!(b.notes.lock().unwrap().iter().any(|n| n.contains("conflict")));

    // 5. deletion propagates, with a local backup
    std::fs::remove_file(b.folder.join(&copy)).unwrap();
    b.sync();
    assert!(a.remote()[&copy].deleted);
    a.sync();
    assert!(a.read(&copy).is_none());
    assert_eq!(a.backups(&copy), 1);

    // 6. files still being written are left alone (neither uploaded nor treated as deleted)
    std::fs::write(a.folder.join("fresh.txt"), b"writing...").unwrap();
    let o = a.engine.pass().ok().unwrap();
    assert!(o.unstable);
    assert!(!a.remote().contains_key("fresh.txt"));

    // 7. editor temp files are ignored
    a.write("db.kdbx.AbC123", b"qt temp file");
    a.write(".hidden", b"x");
    a.sync();
    assert!(!a.remote().contains_key("db.kdbx.AbC123"));

    // 8. a vanished sync folder stops sync instead of deleting everything on the server
    std::fs::rename(&a.folder, a.folder.with_extension("moved")).unwrap();
    assert!(matches!(a.engine.pass(), Err(PassError::Other(_))));
    assert!(!a.remote()["db.kdbx"].deleted);
}
