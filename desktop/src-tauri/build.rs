//! 构建期把 Python 版前端同步到 ui/（单一事实源，防止前端两份漂移），
//! 再走 tauri-build。ui/ 不入版本库、不手改。

use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    sync_ui();
    tauri_build::build()
}

fn static_source_dir() -> PathBuf {
    Path::new(&std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"))
        .join("../../src/session_trail/static")
}

fn sync_ui() {
    let src = static_source_dir();
    let ui = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("ui");
    if !src.is_dir() {
        panic!("前端源目录不存在: {}", src.display());
    }
    let _ = fs::remove_dir_all(&ui);
    copy_dir(&src, &ui);
    println!("cargo:rerun-if-changed={}", src.display());
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("create ui dir");
    for entry in fs::read_dir(src).expect("read_dir static") {
        let entry = entry.expect("dir entry");
        let to = dst.join(entry.file_name());
        if entry.file_type().expect("file_type").is_dir() {
            copy_dir(&entry.path(), &to);
        } else {
            fs::copy(entry.path(), &to).expect("copy ui asset");
        }
    }
}
