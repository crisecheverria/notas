use super::*;

fn vault() -> (tempfile::TempDir, Vault) {
    let dir = tempfile::tempdir().unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    (dir, vault)
}

fn new(title: &str, body: &str, notebook: &str, tags: &[&str]) -> NewNote {
    NewNote {
        title: title.into(),
        body: body.into(),
        notebook: Some(notebook.into()),
        tags: tags.iter().map(|t| t.to_string()).collect(),
        ..Default::default()
    }
}

#[test]
fn create_read_roundtrip() {
    let (_d, v) = vault();
    let note = v
        .create_note(new(
            "Hello World",
            "# Hi\n\nbody",
            "Work/Ideas",
            &["rust", "#Rust", "x"],
        ))
        .unwrap();
    assert_eq!(note.path, "Work/Ideas/hello-world.md");
    assert_eq!(note.tags, vec!["rust", "x"]);
    let read = v.read_note(&note.id).unwrap();
    assert_eq!(read.body, "# Hi\n\nbody");
    assert_eq!(read.notebook, "Work/Ideas");
    let books: Vec<_> = v.notebooks().unwrap().into_iter().map(|b| b.path).collect();
    assert_eq!(books, vec!["Work", "Work/Ideas"]);
}

#[test]
fn update_renames_and_moves() {
    let (_d, v) = vault();
    let note = v.create_note(new("A", "x", "Inbox", &[])).unwrap();
    let updated = v
        .update_note(
            &note.id,
            NoteUpdate {
                title: Some("B title".into()),
                notebook: Some("Archive".into()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated.path, "Archive/b-title.md");
    assert!(!v.root().join("Inbox/a.md").exists());
    assert_eq!(v.read_note(&note.id).unwrap().title, "B title");
}

#[test]
fn patch_requires_unique_match() {
    let (_d, v) = vault();
    let note = v
        .create_note(new("P", "foo bar foo", "Inbox", &[]))
        .unwrap();
    assert!(v.patch_note(&note.id, "foo", "baz", false).is_err());
    let patched = v.patch_note(&note.id, "bar", "qux", false).unwrap();
    assert_eq!(patched.body, "foo qux foo");
    let patched = v.patch_note(&note.id, "foo", "z", true).unwrap();
    assert_eq!(patched.body, "z qux z");
}

#[test]
fn delete_moves_to_trash() {
    let (_d, v) = vault();
    let note = v.create_note(new("Gone", "x", "Inbox", &[])).unwrap();
    v.delete_note(&note.id).unwrap();
    assert!(v.read_note(&note.id).is_err());
    assert!(v.root().join(".trash/Inbox/gone.md").exists());
}

#[test]
fn foreign_files_and_unknown_keys_survive() {
    let (_d, v) = vault();
    fs::create_dir_all(v.root().join("Imported")).unwrap();
    fs::write(
        v.root().join("Imported/plain.md"),
        "---\naliases: [p]\n---\n\nplain body",
    )
    .unwrap();
    let notes = v.list_notes(&NoteFilter::default(), SortBy::Title).unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].title, "plain");
    let id = notes[0].id.clone();
    v.update_note(
        &id,
        NoteUpdate {
            body: Some("changed".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let raw = fs::read_to_string(v.root().join("Imported/plain.md")).unwrap();
    assert!(raw.contains("aliases:"));
    assert!(raw.contains(&format!("id: {id}")));
    assert_eq!(v.read_note(&id).unwrap().body, "changed");
}

#[test]
fn search_tags_backlinks() {
    let (_d, v) = vault();
    let target = v
        .create_note(new("Rust Tips", "use clippy", "Dev", &["rust"]))
        .unwrap();
    v.create_note(new("Journal", "today I read [[Rust Tips]]", "Life", &[]))
        .unwrap();
    v.create_note(new("Other", "nothing here", "Life", &["misc"]))
        .unwrap();

    let hits = v.search("rust", 10).unwrap();
    assert_eq!(hits[0].note.id, target.id);
    assert_eq!(hits.len(), 2);
    assert_eq!(v.search("tag:misc", 10).unwrap().len(), 1);
    assert_eq!(v.search("book:life read", 10).unwrap().len(), 1);
    assert_eq!(v.search("\"read [[rust\"", 10).unwrap().len(), 1);

    let back = v.backlinks(&target.id).unwrap();
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].title, "Journal");

    assert_eq!(
        v.tags().unwrap(),
        vec![("misc".to_string(), 1), ("rust".to_string(), 1)]
    );
}

#[test]
fn backlinks_need_the_whole_title() {
    let (_d, v) = vault();
    let target = v.create_note(new("Rust", "", "Dev", &[])).unwrap();
    v.create_note(new("A", "see [[Rust]]", "Dev", &[])).unwrap();
    v.create_note(new("B", "see [[rust|the language]]", "Dev", &[]))
        .unwrap();
    v.create_note(new("C", "see [[Rust Tips]]", "Dev", &[]))
        .unwrap();
    let mut titles: Vec<_> = v
        .backlinks(&target.id)
        .unwrap()
        .into_iter()
        .map(|n| n.title)
        .collect();
    titles.sort();
    assert_eq!(titles, vec!["A", "B"]);
}

#[test]
fn tags_differing_in_case_are_one_tag() {
    let (_d, v) = vault();
    v.create_note(new("A", "", "Inbox", &["rust"])).unwrap();
    v.create_note(new("B", "", "Inbox", &["rust"])).unwrap();
    v.create_note(new("C", "", "Inbox", &["Rust", "zig"]))
        .unwrap();
    assert_eq!(
        v.tags().unwrap(),
        vec![("rust".to_string(), 3), ("zig".to_string(), 1)]
    );
}

#[test]
fn read_note_sees_changes_made_on_disk() {
    let (_d, v) = vault();
    let note = v.create_note(new("Live", "before", "Inbox", &[])).unwrap();
    assert_eq!(v.read_note(&note.id).unwrap().body, "before");
    let path = v.root().join(&note.path);
    let raw = fs::read_to_string(&path)
        .unwrap()
        .replace("before", "after");
    // Make sure the modification time moves even on coarse clocks.
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(&path, raw).unwrap();
    assert_eq!(v.read_note(&note.id).unwrap().body, "after");
    v.delete_note(&note.id).unwrap();
    assert!(v.read_note(&note.id).is_err());
}

#[test]
fn rejects_paths_outside_vault() {
    let (_d, v) = vault();
    assert!(v.create_notebook("../escape").is_err());
    assert!(v.create_note(new("x", "", "/abs", &[])).is_err());
}

#[test]
fn attachments_are_deduplicated_and_linked_relatively() {
    let (_d, v) = vault();
    let a = v.add_attachment(b"\x89PNGdata", "PNG").unwrap();
    let b = v.add_attachment(b"\x89PNGdata", ".png").unwrap();
    assert_eq!(a, b);
    assert!(a.ends_with(".png"));
    assert!(v.root().join(".attachments").join(&a).is_file());
    assert!(v.add_attachment(b"", "png").is_err());
    assert_eq!(
        v.attachment_markdown("Work/Ideas", &a, "shot"),
        format!("![shot](../../.attachments/{a})")
    );
    assert_eq!(
        v.attachment_markdown("", &a, "x"),
        format!("![x](.attachments/{a})")
    );
    // Attachments never show up as notes or notebooks.
    assert!(v.notebooks().unwrap().is_empty());
}

#[test]
fn excerpt_skips_a_heading_that_repeats_the_title() {
    let (_d, v) = vault();
    let note = v
        .create_note(new(
            "Weekly review",
            "# Weekly review\n\n## Wins\n\n- shipped",
            "Inbox",
            &[],
        ))
        .unwrap();
    // The title heading is skipped; the next heading is the first real content.
    assert_eq!(note.meta().excerpt, "Wins");
    let plain = v
        .create_note(new("Todo", "buy milk", "Inbox", &[]))
        .unwrap();
    assert_eq!(plain.meta().excerpt, "buy milk");
    let only_title = v.create_note(new("Solo", "# Solo", "Inbox", &[])).unwrap();
    assert_eq!(only_title.meta().excerpt, "");
}
