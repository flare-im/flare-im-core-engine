use super::*;

fn key(id: usize) -> BrowserFileKey {
    ("account".to_owned(), format!("blob:{id}"), "message")
}

#[test]
fn idle_uploads_evict_in_recency_order() {
    let mut uploads = BrowserFileUploads::default();
    for id in 0..MAX_BROWSER_FILE_UPLOADS {
        let slot = uploads.acquire(&key(id)).unwrap();
        slot.try_lock().unwrap().completing = true;
    }
    assert!(
        uploads
            .acquire(&key(0))
            .unwrap()
            .try_lock()
            .unwrap()
            .completing
    );

    uploads.acquire(&key(MAX_BROWSER_FILE_UPLOADS)).unwrap();
    assert_eq!(uploads.slots.len(), MAX_BROWSER_FILE_UPLOADS);
    assert!(
        uploads
            .acquire(&key(0))
            .unwrap()
            .try_lock()
            .unwrap()
            .completing
    );
    assert!(
        !uploads
            .acquire(&key(1))
            .unwrap()
            .try_lock()
            .unwrap()
            .completing
    );
}

#[test]
fn active_uploads_share_their_slot_and_cannot_be_evicted() {
    let mut uploads = BrowserFileUploads::default();
    let mut held: Vec<_> = (0..MAX_BROWSER_FILE_UPLOADS)
        .map(|id| uploads.acquire(&key(id)).unwrap())
        .collect();
    let first = uploads.acquire(&key(0)).unwrap();
    assert!(Arc::ptr_eq(&first, &held[0]));
    let next = key(MAX_BROWSER_FILE_UPLOADS);
    assert!(matches!(uploads.acquire(&next), Err(error)
        if error.code() == Some(ErrorCode::ResourceExhausted)));

    held.pop();
    let finished = uploads.acquire(&next).unwrap();
    let waiter = uploads.acquire(&next).unwrap();
    uploads.release_completed(&next, &finished);
    assert!(Arc::ptr_eq(&finished, &waiter));
    assert!(Arc::ptr_eq(&waiter, &uploads.acquire(&next).unwrap()));
    drop(waiter);
    uploads.release_completed(&next, &finished);
    assert!(!Arc::ptr_eq(&finished, &uploads.acquire(&next).unwrap()));
    assert!(Arc::ptr_eq(&first, &uploads.acquire(&key(0)).unwrap()));
}
