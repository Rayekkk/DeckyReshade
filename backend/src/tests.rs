// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md

//! What the tests of several files share.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use dk::net::Cancel;
use proptest::collection::vec;
use proptest::prelude::*;
use serde_json::Value;

thread_local! {
    /// How many more times this thread saves a list of games before it panics there.
    pub(crate) static SAVES: Cell<Option<usize>> = const { Cell::new(None) };
    /// The folders this thread put on the disk, and "" for each save of a list of games.
    pub(crate) static DISK: RefCell<Vec<PathBuf>> = const { RefCell::new(vec![]) };
    /// How many more folders this thread puts on the disk before the disk fails.
    pub(crate) static SYNCS: Cell<Option<usize>> = const { Cell::new(None) };
    /// The user's home folder on this thread, when not the real one.
    pub(crate) static HOME: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// `Manifest::save` calls this first.
pub(crate) fn on_save() {
    DISK.with_borrow_mut(|disk| disk.push(PathBuf::new()));
    assert_ne!(
        SAVES.replace(SAVES.get().and_then(|n| n.checked_sub(1))),
        Some(0),
        "on trial"
    );
}

/// `install::sync_folder` calls this first.
pub(crate) fn on_sync(folder: &Path) -> std::io::Result<()> {
    DISK.with_borrow_mut(|disk| disk.push(folder.to_owned()));
    match SYNCS.replace(SYNCS.get().and_then(|n| n.checked_sub(1))) {
        Some(0) => Err(std::io::Error::from_raw_os_error(5)), // EIO
        _ => Ok(()),
    }
}

/// What the call answers when the plugin is already stopping: no request is sent.
pub(crate) fn stopped<T>(
    call: impl AsyncFnOnce(&Cancel) -> Result<T, dk::Error>,
) -> Result<T, String> {
    let cancel = Cancel::new();
    cancel.cancel();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let answer = rt.block_on(call(&cancel));
    answer.map_err(|e| e.message().to_owned())
}

/// How the generated tests run: no regression files in the repository, fewer cases where each one writes files.
pub(crate) fn cases(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

/// An empty folder of its own, gone with the value.
pub(crate) struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(name: &str) -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("reshade-{name}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// Writes a file, its folders made; returns its path.
    pub fn file(&self, name: &str, data: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, data).unwrap();
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A process that waits until the value is dropped: a shell reading a pipe, so it also ends with the tests.
#[cfg(unix)]
pub(crate) struct Running(std::process::Child);

#[cfg(unix)]
impl Running {
    /// `name`: what it is called in its command line; `var`: one more environment variable.
    pub fn new(name: &str, var: (&str, &str)) -> Self {
        use std::os::unix::process::CommandExt;
        let child = std::process::Command::new("/bin/sh")
            .arg0(name)
            .args(["-c", "read x"])
            .env(var.0, var.1)
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let running = Self(child);
        // Linux shows a new process's name and environment only a moment after it started
        let started = std::time::Instant::now();
        for (file, text) in [("cmdline", name), ("environ", var.1)] {
            let path = format!("/proc/{}/{file}", running.0.id());
            while !String::from_utf8_lossy(&std::fs::read(&path).unwrap()).contains(text) {
                assert!(started.elapsed().as_secs() < 60, "{path} has no {text}");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
        running
    }
}

#[cfg(unix)]
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Any JSON a damaged or foreign file can hold.
pub(crate) fn any_json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        any::<i64>().prop_map(Value::from),
        any::<f64>().prop_map(Value::from),
        any::<String>().prop_map(Value::from),
    ];
    leaf.prop_recursive(3, 16, 4, |inner| {
        let map = vec(("name|files|64|32|[a-z]{0,3}", inner.clone()), 0..4);
        prop_oneof![
            vec(inner, 0..4).prop_map(Value::from),
            map.prop_map(|m| Value::Object(m.into_iter().collect())),
        ]
    })
}
