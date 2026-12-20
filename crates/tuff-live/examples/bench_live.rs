//! Benchmark for `tuff-live` parsing and viewport projection on a ~200 KB note.
//!
//! Run with: `cargo run --release -p tuff-live --example bench_live`

use std::time::Instant;

use tuff_live::{project_line, DocumentSyntax, ProjectionContext, RevealPolicy, TextBuffer};

fn generate_note(target_bytes: usize) -> String {
    let chunk = "## Раздел заметки\n\n\
Текст с **жирным**, *курсивом*, ~~зачёркнутым~~, `кодом` и [ссылкой](https://example.com/a_(b)).\n\
- [ ] Задача для проверки ==подсветки== и [[WikiLink|Алиас]]\n\
- Обычный пункт списка\n\
> Цитата внутри документа\n\n\
```rust\n\
fn example(x: usize) -> usize { x + 1 }\n\
```\n\n";
    let mut out = String::with_capacity(target_bytes + chunk.len());
    while out.len() < target_bytes {
        out.push_str(chunk);
    }
    out
}

fn main() {
    let text = generate_note(200 * 1024);
    let buf = TextBuffer::new(text);
    println!(
        "tuff-live bench: {} bytes ({} KiB), {} lines",
        buf.len(),
        buf.len() / 1024,
        buf.line_count()
    );

    let parse_iters = 20;
    let t0 = Instant::now();
    let mut syn = DocumentSyntax::default();
    for _ in 0..parse_iters {
        syn = DocumentSyntax::parse(&buf);
    }
    let parse_avg = t0.elapsed() / parse_iters;
    println!("full parse avg ({parse_iters} runs): {:?}", parse_avg);

    let proj_iters = 100;
    let viewport_end = 60.min(buf.line_count());
    let sel = 12..12;
    let ctx = ProjectionContext {
        selection: &sel,
        focused_ever: true,
        composing: false,
        search_matches: &[],
        policy: RevealPolicy::PerSpan,
        heading_marks: true,
        mono_task_markers: true,
        has_image_widget: false,
        has_math_widget: false,
        code_fence_is_widget: false,
        callout_labels: None,
    };
    let t1 = Instant::now();
    let mut total_bytes = 0usize;
    for _ in 0..proj_iters {
        for line_ix in 0..viewport_end {
            total_bytes += project_line(&buf, &syn, line_ix, &ctx).visual_text.len();
        }
    }
    let proj_avg = t1.elapsed() / proj_iters;
    println!(
        "60-line viewport projection avg ({proj_iters} runs): {:?} (checksum {total_bytes})",
        proj_avg
    );
}
