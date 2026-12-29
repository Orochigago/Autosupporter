use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;

use autosupporter::core::plate::write_atomic;

/// A reader must never observe a partially written file while `write_atomic`
/// replaces it: every read is either the complete old or the complete new content.
#[test]
fn write_atomic_never_exposes_partial_files_to_readers() {
    let dir = std::env::temp_dir().join(format!(
        "autosupporter_atomic_write_test_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("model_1.stl");

    let v1 = Arc::new(vec![0xAAu8; 2 * 1024 * 1024]);
    let v2 = Arc::new(vec![0x55u8; 512 * 1024]);
    write_atomic(&path, &v1).unwrap();

    let done = Arc::new(AtomicBool::new(false));
    let reader_path = path.clone();
    let done_flag = done.clone();
    let v1_r = v1.clone();
    let v2_r = v2.clone();
    let reader = thread::spawn(move || {
        let mut reads = 0usize;
        while !done_flag.load(Ordering::SeqCst) || reads < 100 {
            let bytes = fs::read(&reader_path).unwrap();
            assert!(
                bytes == *v1_r || bytes == *v2_r,
                "reader observed a torn/partial file ({} bytes)",
                bytes.len()
            );
            reads += 1;
        }
    });

    for i in 0..300 {
        let payload = if i % 2 == 0 { &v2 } else { &v1 };
        write_atomic(&path, payload).unwrap();
    }
    done.store(true, Ordering::SeqCst);
    reader.join().unwrap();

    let final_bytes = fs::read(&path).unwrap();
    assert!(final_bytes == *v1 || final_bytes == *v2);
    let _ = fs::remove_dir_all(&dir);
}
