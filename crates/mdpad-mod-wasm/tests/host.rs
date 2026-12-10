//! Sandbox limits of the WASM host, exercised with tiny `.wat` fixtures.
//!
//! The probes live behind `mdpad_mod_wasm::host_probe` because compiling test
//! code against `WasmPlugin` inside the library took minutes (rustc grinding
//! on the GPUI types); an integration test keeps that out of the gate.

use std::time::{Duration, Instant};

use mdpad_mod_wasm::{host_probe, host_probe_actions};

/// A plugin that answers with a fixed string.
const TEXT: &str = r#"(module
  (memory (export "memory") 1)
  (global $len (mut i32) (i32.const 0))
  (data (i32.const 16) "42 words")
  (func (export "alloc") (param i32) (result i32) i32.const 0)
  (func (export "render") (param i32 i32) (result i32)
    (global.set $len (i32.const 8))
    (i32.const 16))
  (func (export "result_len") (result i32) (global.get $len)))"#;

/// A plugin that answers with its call counter, to prove the host caches.
const COUNTER: &str = r#"(module
  (memory (export "memory") 1)
  (global $calls (mut i32) (i32.const 0))
  (global $len (mut i32) (i32.const 0))
  (func (export "alloc") (param i32) (result i32) i32.const 0)
  (func (export "render") (param i32 i32) (result i32)
    (global.set $calls (i32.add (global.get $calls) (i32.const 1)))
    (i32.store8 (i32.const 32) (i32.add (i32.const 48) (global.get $calls)))
    (global.set $len (i32.const 1))
    (i32.const 32))
  (func (export "result_len") (result i32) (global.get $len)))"#;

/// Never returns: without a fuel budget this freezes the UI thread.
const LOOP: &str = r#"(module
  (memory (export "memory") 1)
  (func (export "alloc") (param i32) (result i32) i32.const 0)
  (func (export "render") (param i32 i32) (result i32)
    (loop $again (br $again))
    (i32.const 0))
  (func (export "result_len") (result i32) (i32.const 0)))"#;

/// Asks for 6 GiB: the store limiter must deny the growth.
const GREEDY: &str = r#"(module
  (memory (export "memory") 1)
  (func (export "alloc") (param i32) (result i32)
    (drop (memory.grow (i32.const 100000)))
    (i32.const 0))
  (func (export "render") (param i32 i32) (result i32) (i32.const 0))
  (func (export "result_len") (result i32) (i32.const 0)))"#;

/// Declares a UI but returns nonsense, like a buggy plugin would.
const BAD_JSON: &str = r#"(module
  (memory (export "memory") 1)
  (global $len (mut i32) (i32.const 0))
  (data (i32.const 16) "not json")
  (func (export "alloc") (param i32) (result i32) i32.const 0)
  (func (export "ui") (param i32 i32) (result i32)
    (global.set $len (i32.const 8))
    (i32.const 16))
  (func (export "ui_len") (result i32) (global.get $len)))"#;

/// Reports a negative length, which used to underflow the host buffer.
const NEGATIVE_LEN: &str = r#"(module
  (memory (export "memory") 1)
  (func (export "alloc") (param i32) (result i32) i32.const 0)
  (func (export "ui") (param i32 i32) (result i32) (i32.const 16))
  (func (export "ui_len") (result i32) (i32.const -1)))"#;

#[test]
fn text_plugin_answers() {
    let (calls, failure) = host_probe(TEXT, &[""]);
    assert_eq!(calls, vec![vec!["42 words".to_owned()]]);
    assert!(failure.is_none(), "{failure:?}");
}

#[test]
fn results_are_cached_until_the_text_changes() {
    let (calls, failure) = host_probe(COUNTER, &["a", "a", "b"]);
    assert!(failure.is_none(), "{failure:?}");
    // The repeated call is served from the cache: the counter stays at 1.
    assert_eq!(
        calls,
        vec![
            vec!["1".to_owned()],
            vec!["1".to_owned()],
            vec!["2".to_owned()]
        ]
    );
}

#[test]
fn infinite_loop_is_stopped_by_fuel() {
    let started = Instant::now();
    let (calls, failure) = host_probe(LOOP, &[""]);
    assert!(calls[0].is_empty(), "no widget survived the trap");
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "guest ran for {:?}",
        started.elapsed()
    );
    let failure = failure.expect("plugin marked failed");
    assert!(
        failure.contains("fuel") || failure.contains("render"),
        "{failure}"
    );
}

#[test]
fn stopped_plugin_is_not_called_again() {
    // Two renders in a row: the second must short-circuit, not trap again.
    let (calls, failure) = host_probe(LOOP, &["", ""]);
    assert!(calls.iter().all(|labels| labels.is_empty()));
    assert!(failure.is_some());
}

#[test]
fn memory_growth_is_limited() {
    let started = Instant::now();
    let (calls, _failure) = host_probe(GREEDY, &[""]);
    assert!(calls[0].is_empty(), "the greedy guest has no answer");
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn bad_json_and_negative_lengths_are_rejected() {
    let (calls, failure) = host_probe(BAD_JSON, &[""]);
    assert!(calls[0].is_empty());
    assert!(
        failure.is_none(),
        "a parse error is not a trap: {failure:?}"
    );

    let (calls, failure) = host_probe(NEGATIVE_LEN, &[""]);
    assert!(calls[0].is_empty());
    assert!(failure.is_none(), "a bad length is not a trap: {failure:?}");
}

/// A guest whose visible state changes when an action arrives.
const INTERACTIVE: &str = r#"(module
  (memory (export "memory") 1)
  (global $seen (mut i32) (i32.const 0))
  (data (i32.const 16) "1")
  (data (i32.const 17) "2")
  (func (export "alloc") (param i32) (result i32) i32.const 0)
  (func (export "render") (param i32 i32) (result i32)
    (if (result i32) (i32.eqz (global.get $seen))
      (then (i32.const 16))
      (else (i32.const 17))))
  (func (export "result_len") (result i32) (i32.const 1))
  (func (export "action") (param i32 i32)
    (global.set $seen (i32.const 1))))"#;

#[test]
fn an_action_invalidates_the_cached_widgets() {
    let (calls, failure) = host_probe_actions(INTERACTIVE, &["", ""], "bump");
    assert!(failure.is_none(), "{failure:?}");
    assert_eq!(
        calls,
        vec![vec!["1".to_owned()], vec!["2".to_owned()],],
        "the second render must reach the guest, not the cache"
    );
}

/// Guest using ABI v2 host imports: `now_ms`, `kv_set`, `kv_get`, and `http_get` (denied without manifest permission).
const ABI_V2_HOST_IMPORTS: &str = r#"(module
  (import "mdpad" "now_ms" (func $now_ms (result i64)))
  (import "mdpad" "kv_set" (func $kv_set (param i32 i32 i32 i32) (result i32)))
  (import "mdpad" "kv_get" (func $kv_get (param i32 i32 i32 i32) (result i32)))
  (import "mdpad" "http_get" (func $http_get (param i32 i32 i32 i32) (result i32)))
  (memory (export "memory") 1)
  (data (i32.const 16) "k")
  (data (i32.const 32) "kv-ok")
  (data (i32.const 64) "https://api.open-meteo.com/v1/forecast")
  (global $out_len (mut i32) (i32.const 0))
  (func (export "alloc") (param i32) (result i32) i32.const 0)
  (func (export "render") (param i32 i32) (result i32)
    (local $t i64)
    (local $n i32)
    (local $http i32)
    (local.set $t (call $now_ms))
    (drop (call $kv_set (i32.const 16) (i32.const 1) (i32.const 32) (i32.const 5)))
    (local.set $n (call $kv_get (i32.const 16) (i32.const 1) (i32.const 128) (i32.const 32)))
    (local.set $http (call $http_get (i32.const 64) (i32.const 38) (i32.const 256) (i32.const 64)))
    (if (i32.and
          (i32.gt_s (i64.gt_s (local.get $t) (i64.const 0)) (i32.const 0))
          (i32.and (i32.eq (local.get $n) (i32.const 5)) (i32.eq (local.get $http) (i32.const -1))))
      (then (global.set $out_len (i32.const 5)))
      (else (global.set $out_len (i32.const 0))))
    (i32.const 128))
  (func (export "result_len") (result i32) (global.get $out_len)))"#;

#[test]
fn abi_v2_host_imports_work_and_block_unpermitted_http() {
    struct DataDirGuard {
        prev: Option<std::ffi::OsString>,
        dir: std::path::PathBuf,
    }
    impl DataDirGuard {
        fn new() -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let dir = std::env::temp_dir().join(format!(
                "mdpad-wasm-host-test-{}-{nanos}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).expect("create temp XDG_DATA_HOME");
            let prev = std::env::var_os("XDG_DATA_HOME");
            std::env::set_var("XDG_DATA_HOME", &dir);
            Self { prev, dir }
        }
    }
    impl Drop for DataDirGuard {
        fn drop(&mut self) {
            match &self.prev {
                Some(v) => std::env::set_var("XDG_DATA_HOME", v),
                None => std::env::remove_var("XDG_DATA_HOME"),
            }
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    let _guard = DataDirGuard::new();
    let (calls, failure) = host_probe(ABI_V2_HOST_IMPORTS, &[""]);
    assert!(failure.is_none(), "{failure:?}");
    assert_eq!(
        calls,
        vec![vec!["kv-ok".to_owned()]],
        "now_ms > 0, kv_set/kv_get roundtrip, and http_get without permission returns -1"
    );
}
