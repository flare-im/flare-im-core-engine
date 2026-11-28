use super::*;

/// 写入盖掉旧内容，不留临时文件；删一个不存在的文件不算错。
#[test]
fn writes_replace_the_file_and_leave_no_temporaries() {
    let dir = std::env::temp_dir().join(format!("flare-atomic-{}", uuid::Uuid::new_v4()));
    let path = dir.join("nested").join("state.json");
    write_atomic(&path, b"{\"v\":1}").unwrap();
    write_atomic(&path, b"{\"v\":2}").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"{\"v\":2}");
    let entries: Vec<_> = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(entries.len(), 1, "{entries:?}");
    remove_if_present(&path).unwrap();
    remove_if_present(&path).unwrap();
    assert!(!path.exists());
    let _ = std::fs::remove_dir_all(&dir);
}
