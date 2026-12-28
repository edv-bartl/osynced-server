//! End-to-end: real server on a random port, two clients in separate folders.

use osynced_server::store::Store;
use osyncedd::Engine;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

struct Setup {
    _server_dir: TempDir,
    url: String,
    tokens: (String, String),
}

async fn server() -> Setup {
    let dir = TempDir::new().unwrap();
    let store = Store::open(dir.path(), true).unwrap();
    let tokens = (store.add_device("laptop").unwrap(), store.add_device("ai-box").unwrap());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { osynced_server::serve(listener, store, 10 << 20).await.unwrap() });
    Setup { _server_dir: dir, url, tokens }
}

fn client(s: &Setup, token: &str) -> (TempDir, Engine) {
    let dir = TempDir::new().unwrap();
    let e = Engine::open(dir.path(), &s.url, "main", token).unwrap();
    (dir, e)
}

fn read(dir: &Path, p: &str) -> String {
    fs::read_to_string(dir.join(p)).unwrap()
}

#[tokio::test]
async fn new_file_reaches_other_client() {
    let s = server().await;
    let (da, mut a) = client(&s, &s.tokens.0);
    let (db, mut b) = client(&s, &s.tokens.1);
    fs::create_dir_all(da.path().join("Projekte")).unwrap();
    fs::write(da.path().join("Projekte/Plan.md"), "hallo\n").unwrap();
    fs::write(da.path().join("bild.png"), [0u8, 159, 146, 150]).unwrap();
    a.sync_all().await.unwrap();
    b.sync_all().await.unwrap();
    assert_eq!(read(db.path(), "Projekte/Plan.md"), "hallo\n");
    assert_eq!(fs::read(db.path().join("bild.png")).unwrap(), [0u8, 159, 146, 150]);
}

#[tokio::test]
async fn both_created_same_file_are_concatenated() {
    let s = server().await;
    let (da, mut a) = client(&s, &s.tokens.0);
    let (db, mut b) = client(&s, &s.tokens.1);
    fs::write(da.path().join("Notiz.md"), "Einkauf: Milch\n").unwrap();
    fs::write(db.path().join("Notiz.md"), "Todo: Server patchen\n").unwrap();
    a.sync_all().await.unwrap();
    b.sync_all().await.unwrap();
    a.sync_all().await.unwrap();
    let expected = "Einkauf: Milch\n\nTodo: Server patchen\n";
    assert_eq!(read(da.path(), "Notiz.md"), expected);
    assert_eq!(read(db.path(), "Notiz.md"), expected);
}

#[tokio::test]
async fn offline_edits_on_different_lines_merge() {
    let s = server().await;
    let (da, mut a) = client(&s, &s.tokens.0);
    let (db, mut b) = client(&s, &s.tokens.1);
    fs::write(da.path().join("n.md"), "1\n2\n3\n4\n5\n").unwrap();
    a.sync_all().await.unwrap();
    b.sync_all().await.unwrap();
    // Both edit "offline", then sync.
    fs::write(da.path().join("n.md"), "1 laptop\n2\n3\n4\n5\n").unwrap();
    fs::write(db.path().join("n.md"), "1\n2\n3\n4\n5 ai\n").unwrap();
    a.sync_all().await.unwrap();
    b.sync_all().await.unwrap();
    a.sync_all().await.unwrap();
    assert_eq!(read(da.path(), "n.md"), "1 laptop\n2\n3\n4\n5 ai\n");
    assert_eq!(read(db.path(), "n.md"), "1 laptop\n2\n3\n4\n5 ai\n");
}

#[tokio::test]
async fn same_line_conflict_is_inline_and_settles() {
    let s = server().await;
    let (da, mut a) = client(&s, &s.tokens.0);
    let (db, mut b) = client(&s, &s.tokens.1);
    fs::write(da.path().join("n.md"), "a\nServer down\nz\n").unwrap();
    a.sync_all().await.unwrap();
    b.sync_all().await.unwrap();
    fs::write(da.path().join("n.md"), "a\nServer seit Montag down\nz\n").unwrap();
    fs::write(db.path().join("n.md"), "a\nServer läuft wieder\nz\n").unwrap();
    a.sync_all().await.unwrap();
    b.sync_all().await.unwrap();
    a.sync_all().await.unwrap();
    let text = read(da.path(), "n.md");
    assert_eq!(text, read(db.path(), "n.md"));
    assert!(text.contains("> [!conflict] laptop"), "{text}");
    assert!(text.contains("Server seit Montag down\n> [!conflict] ai-box"), "{text}");
    assert!(text.contains("Server läuft wieder\n> [!conflict] end\nz\n"), "{text}");
    assert!(!fs::read_dir(da.path()).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().contains("conflict")));

    // No loop: further rounds change nothing on the server.
    let before = a.pull().await.unwrap();
    for _ in 0..3 {
        a.sync_all().await.unwrap();
        b.sync_all().await.unwrap();
    }
    assert!(before.is_empty());
    assert_eq!(read(da.path(), "n.md"), text);

    // Resolving the conflict by hand is a normal edit.
    fs::write(db.path().join("n.md"), "a\nServer läuft wieder\nz\n").unwrap();
    b.sync_all().await.unwrap();
    a.sync_all().await.unwrap();
    assert_eq!(read(da.path(), "n.md"), "a\nServer läuft wieder\nz\n");
}

#[tokio::test]
async fn delete_vs_edit_edit_wins() {
    let s = server().await;
    let (da, mut a) = client(&s, &s.tokens.0);
    let (db, mut b) = client(&s, &s.tokens.1);
    fs::write(da.path().join("n.md"), "x\n").unwrap();
    a.sync_all().await.unwrap();
    b.sync_all().await.unwrap();
    fs::write(da.path().join("n.md"), "x edited\n").unwrap();
    fs::remove_file(db.path().join("n.md")).unwrap();
    a.sync_all().await.unwrap();
    b.sync_all().await.unwrap();
    assert_eq!(read(db.path(), "n.md"), "x edited\n");
}

#[tokio::test]
async fn delete_propagates_and_cleans_empty_folders() {
    let s = server().await;
    let (da, mut a) = client(&s, &s.tokens.0);
    let (db, mut b) = client(&s, &s.tokens.1);
    fs::create_dir_all(da.path().join("Ordner")).unwrap();
    fs::write(da.path().join("Ordner/n.md"), "x\n").unwrap();
    a.sync_all().await.unwrap();
    b.sync_all().await.unwrap();
    assert!(db.path().join("Ordner/n.md").exists());
    fs::remove_dir_all(da.path().join("Ordner")).unwrap();
    a.sync_all().await.unwrap();
    b.sync_all().await.unwrap();
    assert!(!db.path().join("Ordner").exists());
}

#[tokio::test]
async fn very_old_client_still_merges_against_its_base() {
    let s = server().await;
    let (da, mut a) = client(&s, &s.tokens.0);
    let (db, mut b) = client(&s, &s.tokens.1);
    fs::write(da.path().join("n.md"), "kopf\nmitte\nende\n").unwrap();
    a.sync_all().await.unwrap();
    b.sync_all().await.unwrap();
    // b goes offline; a makes 20 revisions.
    for i in 0..20 {
        fs::write(da.path().join("n.md"), format!("kopf {i}\nmitte\nende\n")).unwrap();
        a.sync_all().await.unwrap();
    }
    fs::write(db.path().join("n.md"), "kopf\nmitte\nende von b\n").unwrap();
    b.sync_all().await.unwrap();
    assert_eq!(read(db.path(), "n.md"), "kopf 19\nmitte\nende von b\n");
}

#[tokio::test]
async fn ignores_dotfiles_and_obsidian_config() {
    let s = server().await;
    let (da, mut a) = client(&s, &s.tokens.0);
    let (db, mut b) = client(&s, &s.tokens.1);
    fs::create_dir_all(da.path().join(".obsidian")).unwrap();
    fs::write(da.path().join(".obsidian/app.json"), "{}").unwrap();
    fs::write(da.path().join(".DS_Store"), "x").unwrap();
    fs::write(da.path().join("n.md"), "x\n").unwrap();
    a.sync_all().await.unwrap();
    b.sync_all().await.unwrap();
    assert!(db.path().join("n.md").exists());
    assert!(!db.path().join(".obsidian").exists());
    assert!(!db.path().join(".DS_Store").exists());
}

#[tokio::test]
async fn expired_base_means_server_wins_but_new_files_upload() {
    let s = server().await;
    let (da, mut a) = client(&s, &s.tokens.0);
    let (db, mut b) = client(&s, &s.tokens.1);
    fs::write(da.path().join("n.md"), "kopf\nmitte\nende\n").unwrap();
    a.sync_all().await.unwrap();
    b.sync_all().await.unwrap();
    // b goes offline for a long time; a keeps editing.
    fs::write(da.path().join("n.md"), "kopf neu\nmitte\nende\n").unwrap();
    a.sync_all().await.unwrap();
    // 41 days later the server prunes: b's base (rev 1) is gone.
    let store = Store::open(s._server_dir.path(), true).unwrap();
    let (revs, _) = store.prune(40, chrono_now() + 41 * 86400).unwrap();
    assert_eq!(revs, 1, "only rev 1 is old and not current");
    // b comes back with an old edit and a brand-new file.
    fs::write(db.path().join("n.md"), "kopf\nmitte\nende von b\n").unwrap();
    fs::write(db.path().join("neu.md"), "ganz neu\n").unwrap();
    b.sync_all().await.unwrap();
    a.sync_all().await.unwrap();
    // No merge: server version wins on b ...
    assert_eq!(read(db.path(), "n.md"), "kopf neu\nmitte\nende\n");
    assert_eq!(read(da.path(), "n.md"), "kopf neu\nmitte\nende\n");
    // ... b's text is still in the history, marked.
    let hist = store.history("main", "n.md").unwrap();
    let stale = hist.iter().find(|h| h.note.as_deref() == Some("stale_upload")).expect("stale upload kept");
    assert_eq!(stale.device, "ai-box");
    assert_eq!(
        String::from_utf8(store.get_blob(stale.hash.as_ref().unwrap()).unwrap()).unwrap(),
        "kopf\nmitte\nende von b\n"
    );
    // New files still upload normally.
    assert_eq!(read(da.path(), "neu.md"), "ganz neu\n");
    // And it settles: further rounds change nothing.
    let before = store.history("main", "n.md").unwrap().len();
    b.sync_all().await.unwrap();
    a.sync_all().await.unwrap();
    assert_eq!(store.history("main", "n.md").unwrap().len(), before);
}

#[test]
fn prune_keeps_current_versions_and_recent_history() {
    let dir = TempDir::new().unwrap();
    let st = Store::open(dir.path(), true).unwrap();
    st.put_file("main", "a.md", 0, b"1\n", "x").unwrap();
    st.put_file("main", "a.md", 1, b"2\n", "x").unwrap();
    st.put_file("main", "b.md", 0, b"nur eine Version\n", "x").unwrap();
    // Within 40 days nothing is removed.
    assert_eq!(st.prune(40, chrono_now() + 39 * 86400).unwrap().0, 0);
    // After: only a.md rev 1 goes; current versions (a rev 2, b rev 1) stay, even though they're old.
    assert_eq!(st.prune(40, chrono_now() + 41 * 86400).unwrap().0, 1);
    assert_eq!(st.history("main", "a.md").unwrap().len(), 1);
    assert_eq!(st.history("main", "b.md").unwrap().len(), 1);
    assert_eq!(st.changes("main", 0).unwrap().changes.len(), 2);
}

#[test]
fn file_times_extend_the_year_graph() {
    let dir = TempDir::new().unwrap();
    let st = Store::open(dir.path(), true).unwrap();
    let now = chrono_now();
    st.put_file("main", "alt.md", 0, b"alt\n", "x").unwrap(); // first upload of an old note
    st.put_file("main", "neu.md", 0, b"neu\n", "x").unwrap(); // created via sync
    let year_ago = now - 300 * 86400;
    let month_ago = now - 30 * 86400;
    let files = vec![
        ("alt.md".to_string(), year_ago, month_ago),
        ("neu.md".to_string(), now + 5, now + 5), // times after the upload: ignored
        ("fremd.md".to_string(), year_ago, year_ago), // not on the server: ignored
    ];
    assert_eq!(st.set_file_times("main", &files).unwrap(), 1);
    let act = st.activity(0, i64::MAX).unwrap();
    let at = |t: i64| act.iter().find(|(h, _)| *h == t / 3600).map(|(_, n)| *n).unwrap_or(0);
    assert_eq!(at(year_ago), 1);
    assert_eq!(at(month_ago), 1);
    assert_eq!(at(now), 1, "only neu.md's upload counts now; alt.md's first upload is no change");
    // Day lists: the reported times show up with an empty device; alt.md's first upload does not.
    let day = |t: i64| st.events(t - 43200, t + 43200).unwrap();
    let old = day(year_ago);
    assert_eq!(
        (old.len(), old[0].path.as_str(), old[0].kind.as_str(), old[0].device.as_str()),
        (1, "alt.md", "created", "")
    );
    assert_eq!(day(month_ago)[0].kind, "changed_before");
    let today: Vec<_> = day(now).into_iter().map(|e| (e.path, e.kind, e.device)).collect();
    assert_eq!(today, vec![("neu.md".to_string(), "new".to_string(), "x".to_string())]);
    // A second device that got alt.md by sync (times = download) and repeating both change nothing.
    st.set_file_times("main", &[("alt.md".to_string(), now + 60, now + 60)]).unwrap();
    st.set_file_times("main", &files).unwrap();
    assert_eq!(st.activity(0, i64::MAX).unwrap(), act);
}

#[test]
fn year_graph_reads_kept_versions_and_zero_keeps_all() {
    let dir = TempDir::new().unwrap();
    let st = Store::open(dir.path(), true).unwrap();
    st.put_file("main", "a.md", 0, b"1\n", "x").unwrap();
    st.put_file("main", "a.md", 1, b"2\n", "x").unwrap();
    st.put_file("other", "b.md", 0, b"b\n", "y").unwrap();
    let total = |st: &Store| st.activity(0, i64::MAX).unwrap().iter().map(|(_, n)| n).sum::<u64>();
    assert_eq!(total(&st), 3);
    // 0 days = keep everything.
    assert_eq!(st.prune(0, chrono_now() + 4000 * 86400).unwrap().0, 0);
    assert_eq!(total(&st), 3);
    // Pruned versions are simply gone from the graph too.
    assert_eq!(st.prune(40, chrono_now() + 41 * 86400).unwrap().0, 1);
    assert_eq!(total(&st), 2);
    st.set_keep_days(0).unwrap();
    assert_eq!(st.keep_days().unwrap(), (0, false));
}

fn chrono_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

#[test]
fn old_state_dir_is_migrated() {
    let dir = TempDir::new().unwrap();
    fs::create_dir_all(dir.path().join(".osync")).unwrap();
    fs::write(dir.path().join(".osync/token"), "abc").unwrap();
    osyncedd::migrate_state_dir(dir.path()).unwrap();
    assert!(!dir.path().join(".osync").exists());
    assert_eq!(osyncedd::load_token(dir.path()).as_deref(), Some("abc"));
}

#[test]
fn reading_a_file_is_not_a_change() {
    use notify::EventKind;
    use notify::event::{AccessKind, AccessMode, CreateKind, DataChange, MetadataKind, ModifyKind, RemoveKind};
    use osyncedd::is_content_event;
    // inotify on Linux reports these when the daemon itself reads a file to hash it.
    assert!(!is_content_event(&EventKind::Access(AccessKind::Open(AccessMode::Any))));
    assert!(!is_content_event(&EventKind::Access(AccessKind::Read)));
    assert!(!is_content_event(&EventKind::Access(AccessKind::Close(AccessMode::Read))));
    assert!(!is_content_event(&EventKind::Modify(ModifyKind::Metadata(MetadataKind::AccessTime))));
    // Real changes.
    assert!(is_content_event(&EventKind::Access(AccessKind::Close(AccessMode::Write))));
    assert!(is_content_event(&EventKind::Modify(ModifyKind::Data(DataChange::Content))));
    assert!(is_content_event(&EventKind::Create(CreateKind::File)));
    assert!(is_content_event(&EventKind::Remove(RemoveKind::File)));
}

#[tokio::test]
async fn daemon_sends_file_times_of_new_uploads() {
    let s = server().await;
    let (da, mut a) = client(&s, &s.tokens.0);
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(200 * 86400);
    fs::write(da.path().join("alt.md"), "alt\n").unwrap();
    fs::File::options().write(true).open(da.path().join("alt.md")).unwrap().set_modified(old).unwrap();
    a.sync_all().await.unwrap();
    let store = Store::open(s._server_dir.path(), true).unwrap();
    let hour = old.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64 / 3600;
    let act = store.activity(0, i64::MAX).unwrap();
    assert_eq!(act, vec![(hour, 1)], "the old change counts, the first upload does not");
    // A second client gets the file by sync: its (download) times are not sent, nothing changes.
    let (_db, mut b) = client(&s, &s.tokens.1);
    b.sync_all().await.unwrap();
    a.sync_all().await.unwrap();
    assert_eq!(store.activity(0, i64::MAX).unwrap(), act);
}

#[tokio::test]
async fn osyncedignore_keeps_files_local_in_both_directions() {
    let s = server().await;
    let (da, mut a) = client(&s, &s.tokens.0);
    let (db, mut b) = client(&s, &s.tokens.1);
    // a ignores build/ and *.log: neither uploaded nor deleted on the server.
    fs::write(da.path().join(".osyncedignore"), "# local only\nbuild/\n*.log\n!keep.log\n").unwrap();
    a.reload_ignore().unwrap();
    fs::create_dir_all(da.path().join("build/sub")).unwrap();
    fs::write(da.path().join("build/sub/x.md"), "x\n").unwrap();
    fs::write(da.path().join("debug.log"), "x\n").unwrap();
    fs::write(da.path().join("keep.log"), "k\n").unwrap();
    fs::write(da.path().join("n.md"), "n\n").unwrap();
    a.sync_all().await.unwrap();
    b.sync_all().await.unwrap();
    assert!(db.path().join("n.md").exists());
    assert!(db.path().join("keep.log").exists());
    assert!(!db.path().join("build").exists());
    assert!(!db.path().join("debug.log").exists());

    // b uploads a file that a ignores: a does not download it.
    fs::write(db.path().join("other.log"), "o\n").unwrap();
    b.sync_all().await.unwrap();
    a.sync_all().await.unwrap();
    assert!(!da.path().join("other.log").exists());

    // Deleting an ignored file that was synced before does not delete it on the server.
    fs::write(da.path().join(".osyncedignore"), "n.md\n").unwrap();
    a.sync_all().await.unwrap(); // reload: *.log no longer ignored → other.log arrives
    assert_eq!(read(da.path(), "other.log"), "o\n");
    fs::remove_file(da.path().join("n.md")).unwrap();
    a.sync_all().await.unwrap();
    b.sync_all().await.unwrap();
    assert!(db.path().join("n.md").exists());
}
