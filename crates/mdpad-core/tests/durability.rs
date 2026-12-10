//! Crash-safety guarantees: the draft and the config survive bad bytes and
//! are never left half-written.
//!
//! `XDG_*` are process-wide, so everything lives in one test.

use std::fs;

use mdpad_core::config::{config_path, Config, DeleteMode};
use mdpad_core::store::{self, Draft, DRAFT_VERSION};

#[test]
fn draft_and_config_survive_bad_writes() {
    let root = std::env::temp_dir().join(format!("mdpad-durability-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    std::env::set_var("XDG_DATA_HOME", root.join("data"));
    std::env::set_var("XDG_CONFIG_HOME", root.join("config"));

    // A draft written by this version carries its format version and is
    // compact. `saved` differs from `content` here, so it is stored.
    let draft = Draft {
        content: "# привет".to_owned(),
        name: "a.md".to_owned(),
        ..Default::default()
    };
    draft.save().unwrap();
    let raw = fs::read_to_string(store::draft_path()).unwrap();
    assert!(raw.contains("\"version\":2"), "{raw}");
    assert!(!raw.contains("\\n"), "compact JSON, no pretty-print: {raw}");
    let loaded = Draft::load().expect("draft loads");
    assert_eq!(loaded.version, DRAFT_VERSION);
    assert_eq!(loaded.content, "# привет");
    assert_eq!(loaded.saved, "", "an explicit non-derived saved survives");

    // A file-backed draft stores the document once: `MdPad::new` rebuilds
    // `saved` from `content` for those, so the second copy is not on disk.
    let note = "# заметка\n\nтекст\n";
    let file_draft = Draft {
        content: note.to_owned(),
        saved: note.to_owned(),
        path: Some("/notes/заметка.md".to_owned()),
        ..Default::default()
    };
    file_draft.save().unwrap();
    let raw = fs::read_to_string(store::draft_path()).unwrap();
    assert!(!raw.contains("\"saved\""), "{raw}");
    assert_eq!(
        raw.matches("текст").count(),
        1,
        "the buffer is stored once: {raw}"
    );
    let loaded = Draft::load().expect("file-backed draft loads");
    assert_eq!(loaded.content, note);
    assert_eq!(loaded.path.as_deref(), Some("/notes/заметка.md"));
    assert_eq!(loaded.saved, note, "restored clean, as before");

    // Nothing is left behind by the atomic write.
    let leftovers = temp_files(store::data_dir());
    assert!(leftovers.is_empty(), "temp files: {leftovers:?}");

    // Drafts written by the web/egui versions carry no version field.
    fs::write(
        store::draft_path(),
        r#"{"content":"legacy","saved":"legacy","name":"old.md","mode":"split","theme":"light","sidebar_open":true}"#,
    )
    .unwrap();
    let legacy = Draft::load().expect("legacy draft loads");
    assert_eq!(
        legacy.version, DRAFT_VERSION,
        "old drafts are migrated in memory"
    );
    assert_eq!(legacy.content, "legacy");

    // A version 1 draft (pretty JSON, `saved` always written) still loads with
    // every field intact.
    fs::write(
        store::draft_path(),
        "{\n  \"version\": 1,\n  \"content\": \"v1\",\n  \"saved\": \"v0\",\n  \"name\": \"old.md\",\n  \"mode\": \"edit\",\n  \"theme\": \"dark\",\n  \"sidebar_open\": false\n}",
    )
    .unwrap();
    let v1 = Draft::load().expect("version 1 draft loads");
    assert_eq!(v1.version, 1, "a known older version is not rewritten");
    assert_eq!(v1.content, "v1");
    assert_eq!(v1.saved, "v0");
    assert_eq!(v1.mode, mdpad_core::store::ViewMode::Edit);
    assert!(!v1.sidebar_open);

    // A corrupt draft is parked next to the original instead of being lost.
    fs::write(store::draft_path(), "{ not json").unwrap();
    assert!(Draft::load().is_none());
    assert!(
        !store::draft_path().exists(),
        "corrupt draft was moved aside"
    );
    let parked: Vec<String> = fs::read_dir(store::data_dir())
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("draft.json.corrupt-"))
        .collect();
    assert_eq!(parked.len(), 1, "{parked:?}");
    assert_eq!(
        fs::read_to_string(store::data_dir().join(&parked[0])).unwrap(),
        "{ not json"
    );

    // Saving over the missing draft recreates it, still without temp files.
    Draft::default().save().unwrap();
    assert!(store::draft_path().exists());
    assert!(temp_files(store::data_dir()).is_empty());

    // Config saves keep user comments and keys this build does not know.
    let path = config_path();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        "# мой комментарий\n\n[ui]\nfont_size = 15.0\n\n[custom]\nkeep = \"yes\"\n",
    )
    .unwrap();
    let mut config = Config::load();
    config.ui.font_size = 16.0;
    config.save().unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("# мой комментарий"), "{text}");
    assert!(text.contains("keep = \"yes\""), "{text}");
    assert!(text.contains("font_size = 16"), "{text}");
    assert!(temp_files(store::data_dir()).is_empty());

    // `[vault] delete` defaults to the trash and survives a reload.
    assert_eq!(config.vault.delete, DeleteMode::Trash);
    let reloaded = Config::load();
    assert_eq!(reloaded.vault.delete, DeleteMode::Trash);
    assert_eq!(reloaded.ui.font_size, 16.0);

    // A managed table that ends up empty is dropped instead of staying behind
    // as a stale header in the user's file.
    fs::write(
        &path,
        "[pinned.ui]\nfont_size = 15.0\n\n[slots]\nsidebar = \"sidebar\"\n\n[custom]\nkeep = \"yes\"\n",
    )
    .unwrap();
    let mut config = Config::load();
    config.pinned = Default::default();
    config.slots.clear();
    config.save().unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(!text.contains("[pinned]"), "empty [pinned] stayed: {text}");
    assert!(!text.contains("[slots]"), "empty [slots] stayed: {text}");
    assert!(text.contains("keep = \"yes\""), "{text}");

    fs::remove_dir_all(&root).unwrap();
}

fn temp_files(dir: std::path::PathBuf) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp"))
        .collect()
}
