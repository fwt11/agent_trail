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
    // rust-embed 读 ui/ 属宏展开期行为，cargo 不追踪其内容变化——前端改了但
    // ui/ 变化不会触发主 crate 重编（0.2.8 踩坑）。这里把 ui/ 内容哈希注入
    // 环境变量：内容一变，主 crate 必然重编，嵌入的永远是最新前端。
    let hash = ui_content_hash(&ui);
    println!("cargo:rustc-env=SESSION_TRAIL_UI_HASH={hash:x}");
    println!("cargo:rerun-if-changed={}", ui.display());
}

fn ui_content_hash(dir: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    fn walk(dir: &Path, hasher: &mut std::collections::hash_map::DefaultHasher) {
        let mut entries: Vec<PathBuf> = fs::read_dir(dir)
            .expect("read_dir ui")
            .map(|entry| entry.expect("dir entry").path())
            .collect();
        entries.sort(); // 稳定顺序
        for path in entries {
            if path.is_dir() {
                walk(&path, hasher);
            } else {
                path.hash(hasher);
                std::fs::read(&path).expect("read ui asset").hash(hasher);
            }
        }
    }
    walk(dir, &mut hasher);
    hasher.finish()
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
