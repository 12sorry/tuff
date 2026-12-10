//! Stage 4 («Производительность») measurement harness.
//!
//! Measures the hot paths the performance stage will touch, on a synthetic
//! ~200 KB note, and prints medians so before/after numbers come from the same
//! binary and the same bytes. No criterion: `std::time::Instant`, a warmup and
//! a median of `RUNS` runs is all a kernel this size needs, and it keeps the
//! dependency tree untouched.
//!
//! Run it with `cargo run --release -p mdpad-core --example bench`
//! (`--emit <path>` also writes the generated note out for inspection).
//!
//! What is synthetic: the note itself (generated in this file, byte-identical
//! on every run), the vault tree (200 small notes) and the draft playback.
//! What is real: `fsx::write_atomic`, `store::Draft::{save,load}`,
//! `store::DraftWriter`, `vault::scan`, `vim_state` undo pushes and
//! `format::apply` are the production functions, called with production-shaped
//! input.
//!
//! What it cannot measure: anything that needs a GPUI window or an event loop
//! — the keystroke→`persist_draft` latency inside `MdPad::sync_from_editor`,
//! the `rfd` dialog stalls, preview rendering and typing CPU. The draft and
//! note cases below are the same `fsx::write_atomic`/`Draft::save` work those
//! paths do, without the UI thread around them.

use std::fs;
use std::hint::black_box;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use mdpad_core::format::{self, FormatAction};
use mdpad_core::fsx;
use mdpad_core::store::{self, Draft, DraftWriter};
use mdpad_core::vault;
use mdpad_core::vault_ops::VaultOps;
use mdpad_core::vim_state::{VimSnapshot, VimState};

/// Timed runs per case, after the untimed warmup.
const RUNS: usize = 21;
/// Untimed runs in front of every case, to warm the page cache and the code.
const WARMUP: usize = 3;
/// Target size of the generated note: 200 KiB.
const TARGET_BYTES: usize = 200 * 1024;
/// Notes created for the vault-scan case.
const VAULT_NOTES: usize = 200;
/// Snapshot depth the undo case pushes: `UndoState::LIMIT`.
const UNDO_DEPTH: usize = 100;

fn main() -> io::Result<()> {
    let mut emit: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--emit" => {
                emit = Some(PathBuf::from(args.next().unwrap_or_else(|| {
                    eprintln!("--emit needs a path");
                    std::process::exit(2);
                })));
            }
            "--help" | "-h" => {
                println!("usage: bench [--emit <path>]");
                println!("  --emit  write the generated ~200 KB note to <path>");
                return Ok(());
            }
            other => {
                eprintln!("unknown argument: {other}");
                std::process::exit(2);
            }
        }
    }

    let note = generate_note();
    if let Some(path) = &emit {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        fs::write(path, &note)?;
        println!("wrote {} bytes to {}", note.len(), path.display());
        return Ok(());
    }

    let root = temp_root()?;
    // `Draft::{save,load}` resolve their path through `XDG_DATA_HOME`; pointing
    // it at the sandbox keeps the real `~/.local/share/mdpad` untouched.
    std::env::set_var("XDG_DATA_HOME", root.join("data"));
    let note_path = root.join("notes/заметка.md");
    let vault_root = root.join("vault");

    let vault_notes = build_vault(&vault_root)?;
    let scanned = vault::scan(&vault_root);
    assert_eq!(scanned.notes, vault_notes, "vault fixture drifted");
    let draft = Draft {
        content: note.clone(),
        saved: note.clone(),
        name: "заметка.md".to_owned(),
        path: Some(note_path.to_string_lossy().into_owned()),
        ..Draft::default()
    };
    draft.save()?;

    let profile = if cfg!(debug_assertions) {
        "dev — numbers are meaningless, use --release"
    } else {
        "release"
    };
    println!("tuff bench — {profile}");
    println!(
        "note: {} bytes ({} KiB), fnv1a64 {:016x}",
        note.len(),
        note.len() / 1024,
        fnv1a64(note.as_bytes())
    );
    println!(
        "vault: {vault_notes} notes in {} folders, scan reports {} notes",
        scanned.folders, scanned.notes
    );
    println!(
        "method: median of {RUNS} runs, {WARMUP} warmup runs discarded; temp dir {}",
        root.display()
    );
    println!();
    println!(
        "{:<30} {:>11} {:>11} {:>11}  notes",
        "case", "median", "min", "max"
    );
    println!("{}", "-".repeat(100));

    // --- draft: the per-keystroke path --------------------------------
    let content = note.clone();
    let saved = note.clone();
    row(
        "draft_clone (content+saved)",
        measure(|| {
            black_box(content.clone());
            black_box(saved.clone());
        }),
        "what current_draft() copies",
    );
    row(
        "draft_dirty_compare",
        measure(|| {
            black_box(black_box(&content) != black_box(&saved));
        }),
        "dirty flag: full 2x200 KiB memcmp",
    );
    row(
        "draft_serialise",
        measure(|| {
            black_box(black_box(&draft).to_json().unwrap());
        }),
        "serde_json::to_string: compact, `saved` omitted",
    );
    let json = draft.to_json().unwrap();
    let json_path = root.join("draft-json.json");
    row(
        "draft_write_atomic",
        measure(|| {
            fsx::write_atomic(black_box(&json_path), black_box(json.as_bytes())).unwrap();
        }),
        &format!("{} bytes, tmp+rename, warm cache", json.len()),
    );
    row(
        "draft_gate (x1000)",
        measure(|| {
            let now = Instant::now();
            for _ in 0..1000 {
                black_box(store::draft_write_due(black_box(now), now, Some(now)));
            }
        }),
        "pure write gate: dirty flag + interval, runs per keystroke",
    );
    // The whole UI-thread cost of a change now: copy the buffer into the
    // writer's pending draft, in place. The writer is never pumped here, so
    // this is exactly what a keystroke costs while the gate holds the write
    // back — the serialise and the write itself moved to the background
    // executor.
    let background = DraftWriter::new();
    let (content, saved, name) = (note.clone(), note.clone(), "заметка.md".to_owned());
    row(
        "draft_handoff (UI thread)",
        measure(|| {
            background.update(|draft| {
                draft.content.clone_from(&content);
                draft.saved.clone_from(&saved);
                draft.name.clone_from(&name);
            });
        }),
        "refresh the pending draft in place: memcpy, no serialise, no disk",
    );
    row(
        "draft_save (Draft::save)",
        measure(|| {
            draft.save().unwrap();
            black_box(());
        }),
        "serialise + write_atomic, as in persist_draft",
    );
    row(
        "draft_load (Draft::load)",
        measure(|| {
            black_box(Draft::load());
        }),
        "read_to_string + from_str",
    );

    // --- note save and read ------------------------------------------
    row(
        "note_save_atomic",
        measure(|| {
            fsx::write_atomic(black_box(&note_path), black_box(note.as_bytes())).unwrap();
        }),
        "fsx::write_atomic of the 200 KiB markdown",
    );
    row(
        "note_read",
        measure(|| {
            black_box(fs::read_to_string(black_box(&note_path)).unwrap());
        }),
        "fs::read_to_string, page-cache warm",
    );

    // --- vault scan ---------------------------------------------------
    row(
        "vault_scan",
        measure(|| {
            black_box(vault::scan(black_box(&vault_root)));
        }),
        &format!("{VAULT_NOTES} notes, {} folders", scanned.folders),
    );

    // --- vault point updates ------------------------------------------
    // Create, paste, duplicate, move, rename and delete edit the sidebar tree
    // in place now; a full scan is only the fallback. Two vault sizes show
    // that the price follows the parent's children, not the note count.
    let small_root = root.join("vault-small");
    let small_notes = build_small_vault(&small_root)?;
    let small_scanned = vault::scan(&small_root);
    assert_eq!(small_scanned.notes, small_notes, "small vault drifted");
    row(
        "vault_scan_small",
        measure(|| {
            black_box(vault::scan(black_box(&small_root)));
        }),
        &format!("{small_notes} notes, {} folders", small_scanned.folders),
    );

    // The probe notes are written after the scans, so each timed run inserts a
    // note the tree does not list yet and then removes it — net zero, so both
    // the vault size and the fixture stay put across runs.
    let probe = vault_root.join("point-probe.md");
    let small_probe = small_root.join("point-probe.md");
    let mut big_tree = vault::scan(&vault_root);
    let mut small_tree = vault::scan(&small_root);
    // Scanned before the probes exist, so their counts stay at the fixture.
    let mut big_ops = VaultOps::new(Some(vault::scan(&vault_root)), None);
    let mut small_ops = VaultOps::new(Some(vault::scan(&small_root)), None);
    fs::write(&probe, "")?;
    fs::write(&small_probe, "")?;
    let insert_big = measure(|| {
        assert!(big_tree.insert_subtree(&probe));
        assert!(big_tree.remove_subtree(&probe));
    });
    row(
        "vault_insert_200",
        insert_big,
        "point update, tree only: insert + remove one note",
    );
    let insert_small = measure(|| {
        assert!(small_tree.insert_subtree(&small_probe));
        assert!(small_tree.remove_subtree(&small_probe));
    });
    row(
        "vault_insert_small",
        insert_small,
        "point update, tree only: insert + remove one note",
    );

    // The whole operation path: `VaultOps` point update plus the filesystem.
    let ops_big = measure(|| {
        let path = big_ops.create_note(&vault_root, "проба").unwrap();
        assert!(big_ops.remove_entry(&path, false, false).unwrap().is_none());
    });
    row(
        "vault_ops_create_200",
        ops_big,
        "create_note + remove_entry: write_atomic, insert, remove, unlink",
    );
    let ops_small = measure(|| {
        let path = small_ops.create_note(&small_root, "проба").unwrap();
        assert!(small_ops
            .remove_entry(&path, false, false)
            .unwrap()
            .is_none());
    });
    row(
        "vault_ops_create_small",
        ops_small,
        "create_note + remove_entry: write_atomic, insert, remove, unlink",
    );
    fs::remove_file(&probe)?;
    fs::remove_file(&small_probe)?;
    assert_eq!(big_tree.notes, vault_notes, "point update lost a note");
    assert_eq!(small_tree.notes, small_notes, "point update lost a note");
    assert_eq!(big_ops.vault().unwrap().notes, vault_notes);
    assert_eq!(small_ops.vault().unwrap().notes, small_notes);
    println!(
        "  point update: {:.1}x the notes ({vault_notes} vs {small_notes}) costs {:.2}x on the \
         tree and {:.2}x end to end — the parent's children, not the vault, set the price",
        vault_notes as f64 / small_notes as f64,
        ratio(insert_big.median, insert_small.median),
        ratio(ops_big.median, ops_small.median),
    );
    println!();

    // --- Vim undo -----------------------------------------------------
    let undo_stat = measure(|| {
        let mut vim = VimState::new(true);
        for step in 0..UNDO_DEPTH {
            vim.push_undo(VimSnapshot::new(snapshot_text(&note, step), note.len()));
        }
        black_box(vim.undo_depth());
    });
    row(
        "undo_push_100",
        undo_stat,
        &format!("delta + push, {UNDO_DEPTH} steps"),
    );
    println!(
        "  per snapshot: {} (cut a delta against the newer copy, drop the old buffer)",
        duration(undo_stat.median / UNDO_DEPTH as u32),
    );
    row(
        "undo_dedupe_hit",
        measure(|| {
            let mut vim = VimState::new(true);
            vim.push_undo(VimSnapshot::new(note.clone(), 0));
            // Same text again: compared with the newest buffer, not pushed.
            vim.push_undo(VimSnapshot::new(note.clone(), 0));
            black_box(vim.undo_depth());
        }),
        "identical buffer: one full-buffer compare, no push",
    );

    // Drain a full stack once: time the presses on their own, then rebuild it
    // and prove every step comes back byte-identical — the deltas may be
    // smaller, never lossy.
    let build = |vim: &mut VimState| {
        for step in 0..UNDO_DEPTH {
            vim.push_undo(VimSnapshot::new(snapshot_text(&note, step), note.len()));
        }
    };
    let mut vim = VimState::new(true);
    build(&mut vim);
    let depth = vim.undo_depth();
    assert_eq!(depth, UNDO_DEPTH, "the bench note keeps the full depth");
    let held = vim.undo_bytes();
    let start = Instant::now();
    for _ in 0..depth {
        let previous = vim
            .take_undo(VimSnapshot::new(String::new(), 0))
            .expect("a step back per snapshot");
        black_box(previous.into_parts().0);
    }
    let pressed = start.elapsed();

    let mut vim = VimState::new(true);
    build(&mut vim);
    let mut rebuilt = 0usize;
    for step in (0..depth).rev() {
        let (text, _) = vim
            .take_undo(VimSnapshot::new(String::new(), 0))
            .expect("a step back per snapshot")
            .into_parts();
        assert_eq!(
            text,
            snapshot_text(&note, step),
            "undo step {step} is lossy"
        );
        rebuilt += text.len();
    }
    println!(
        "undo memory: {depth} snapshots hold {} KiB of text — newest buffer whole, {} older \
         steps as deltas; estimate: sum of stored text, excludes Vec header and allocator slack",
        held / 1024,
        depth - 1
    );
    println!(
        "undo replay: {depth} presses in {} ({} per press, buffer rebuilt each time), \
         {rebuilt} bytes rebuilt and every step byte-identical",
        duration(pressed),
        duration(pressed / depth as u32)
    );
    println!();

    // --- format -------------------------------------------------------
    let (from, to) = list_line_range(&note);
    row(
        "format_bold_block",
        measure(|| {
            let mut text = note.clone();
            black_box(format::apply(
                black_box(&mut text),
                black_box(from..to),
                FormatAction::Bold,
            ));
        }),
        &format!(
            "Bold on one list line ({} B at {from}..{to}), char-index pass is O(n)",
            to - from
        ),
    );
    row(
        "format_list_line",
        measure(|| {
            let mut text = note.clone();
            black_box(format::apply(
                black_box(&mut text),
                black_box(from..to),
                FormatAction::List,
            ));
        }),
        "`- ` prefix toggle on the same line",
    );

    fs::remove_dir_all(&root)?;
    Ok(())
}

// --- measurement -----------------------------------------------------

#[derive(Clone, Copy)]
struct Stat {
    median: Duration,
    min: Duration,
    max: Duration,
}

fn measure(mut body: impl FnMut()) -> Stat {
    for _ in 0..WARMUP {
        body();
    }
    let mut samples = Vec::with_capacity(RUNS);
    for _ in 0..RUNS {
        let start = Instant::now();
        body();
        samples.push(start.elapsed());
    }
    samples.sort_unstable();
    Stat {
        median: samples[RUNS / 2],
        min: samples[0],
        max: samples[RUNS - 1],
    }
}

fn row(case: &str, stat: Stat, note: &str) {
    println!(
        "{case:<30} {:>11} {:>11} {:>11}  {note}",
        duration(stat.median),
        duration(stat.min),
        duration(stat.max)
    );
}

fn duration(value: Duration) -> String {
    let micros = value.as_secs_f64() * 1e6;
    if micros >= 1000.0 {
        format!("{:.3} ms", micros / 1000.0)
    } else {
        format!("{micros:.1} µs")
    }
}

/// `a / b` for two medians, guarded against a zero denominator.
fn ratio(a: Duration, b: Duration) -> f64 {
    a.as_secs_f64() / b.as_secs_f64().max(f64::MIN_POSITIVE)
}

// --- fixtures --------------------------------------------------------

const HEADER: &str = concat!(
    "# Заметка для замеров производительности\n",
    "\n",
    "Синтетический документ ~200 КБ для этапа 4: заголовки, списки, блоки кода,\n",
    "таблица и кириллица. Байты не зависят от времени, окружения и версии Rust:\n",
    "один и тот же файл на каждом запуске, поэтому «до» и «после» сравнимы.\n",
    "\n",
    "- разделы идут подряд, по одному на ~1,4 КБ;\n",
    "- размер подгоняется числом разделов, а не обрезкой;\n",
    "- последний раздел закрывает документ.\n",
    "\n",
);

const TAIL: &str = concat!(
    "## Конец заметки\n",
    "\n",
    "Документ сгенерирован `crates/mdpad-core/examples/bench.rs`.\n",
);

/// One section; every occurrence of the number is zero-padded to three digits,
/// so all sections have exactly the same byte length.
fn section(index: usize) -> String {
    format!(
        "## Раздел {index:03} — таблицы, списки и код\n\
         \n\
         Абзац с кириллицей: переносы, «ёлочки», длинные тире — и смесь латиницы\n\
         с кириллицей в одной строке (`usize`, `String`, `Vec<u8>`).\n\
         \n\
         - пункт списка с `inline`-кодом и **жирным** фрагментом;\n\
         - второй пункт, *курсив* и [ссылка](https://example.com/раздел-{index:03});\n\
         - третий пункт: 42 % и 3,14 — цифры рядом с текстом.\n\
         \n\
         1. нумерованный шаг один;\n\
         2. нумерованный шаг два;\n\
         3. нумерованный шаг три.\n\
         \n\
         ```rust\n\
         fn раздел_{index:03}(значение: usize) -> usize {{\n\
         значение.saturating_mul(2).max(1)\n\
         }}\n\
         ```\n\
         \n\
         | Колонка | Значение | Комментарий |\n\
         | --- | ---: | --- |\n\
         | раздел | {index:03} | кириллица и латиница |\n\
         | байты | 204800 | цель по размеру |\n\
         | ширина | 80 | строки переносятся |\n\
         \n\
         > Цитата: «сначала замер, потом оптимизация» — девиз этапа.\n\
         \n\
         Конец раздела {index:03}.\n\
         \n"
    )
}

/// The ~200 KB note: header, as many full sections as fit, closing section.
fn generate_note() -> String {
    let body = TARGET_BYTES.saturating_sub(HEADER.len() + TAIL.len());
    let section_len = section(1).len();
    let count = body / section_len;

    let mut note = String::with_capacity(TARGET_BYTES);
    note.push_str(HEADER);
    for index in 1..=count {
        let chunk = section(index);
        debug_assert_eq!(chunk.len(), section_len, "section length must be fixed");
        note.push_str(&chunk);
    }
    note.push_str(TAIL);
    note
}

/// A snapshot body of exactly the note's size that differs per `step`.
///
/// Built with `String::with_capacity(note.len())` and filled without a realloc,
/// the way `content.clone()` behaves in `MdPad`: the capacity measured below is
/// what the undo stack really holds (an in-place append would double it). The
/// differing bytes sit in the trailing ASCII block, so `push_undo`'s dedupe
/// compare runs the whole buffer, the worst case for one keystroke.
fn snapshot_text(note: &str, step: usize) -> String {
    let head = note.len() - 3;
    let mut text = String::with_capacity(note.len());
    text.push_str(&note[..head]);
    text.push_str(&format!("{step:03}"));
    text
}

/// Byte range of the last `- пункт списка` line: a realistic toolbar-Bold
/// selection near the end of the document.
fn list_line_range(note: &str) -> (usize, usize) {
    let marker = "\n- пункт списка";
    let start = note.rfind(marker).map_or(0, |at| at + 1);
    let end = note[start..].find('\n').map_or(note.len(), |at| start + at);
    (start, end)
}

/// Deterministic FNV-1a of the fixture, so a changed generator is visible in
/// the log instead of silently invalidating a before/after comparison.
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Sandbox directory for every file the harness writes.
fn temp_root() -> io::Result<PathBuf> {
    let root = std::env::temp_dir().join(format!("mdpad-bench-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root)?;
    Ok(root)
}

/// 200 notes in 8 folders, plus the files a real vault has but the scan must
/// skip: `.obsidian/`, `.trash/`, a JSON and a PNG.
fn build_vault(root: &Path) -> io::Result<usize> {
    fs::create_dir_all(root)?;
    let mut notes = 0;
    for index in 0..40 {
        let path = root.join(format!("root-note-{index:03}.md"));
        fs::write(path, "# корневая заметка\n\nтекст\n")?;
        notes += 1;
    }
    for folder in 0..8 {
        let dir = root.join(format!("папка-{folder}"));
        fs::create_dir_all(&dir)?;
        for index in 0..20 {
            fs::write(
                dir.join(format!("заметка-{folder}-{index:02}.md")),
                "# заметка\n\nтекст\n",
            )?;
            notes += 1;
        }
    }
    fs::create_dir_all(root.join(".obsidian"))?;
    fs::write(root.join(".obsidian/app.json"), "{}\n")?;
    fs::create_dir_all(root.join(".trash"))?;
    fs::write(root.join(".trash/удалённая.md"), "# в корзине\n")?;
    fs::create_dir_all(root.join("assets"))?;
    fs::write(root.join("assets/data.json"), "{}\n")?;
    fs::write(root.join("assets/картинка.png"), b"\x89PNG\r\n\x1a\n")?;
    assert_eq!(notes, VAULT_NOTES, "vault fixture drifted");
    Ok(notes)
}

/// 30 notes in 3 folders plus the root: the size a point update must not
/// depend on, measured against the 200-note vault above.
fn build_small_vault(root: &Path) -> io::Result<usize> {
    fs::create_dir_all(root)?;
    let mut notes = 0;
    for index in 0..6 {
        fs::write(root.join(format!("корень-{index:02}.md")), "# корень\n")?;
        notes += 1;
    }
    for folder in 0..3 {
        let dir = root.join(format!("папка-{folder}"));
        fs::create_dir_all(&dir)?;
        for index in 0..8 {
            fs::write(dir.join(format!("заметка-{index:02}.md")), "# заметка\n")?;
            notes += 1;
        }
    }
    Ok(notes)
}
