//! Bounded NSPasteboard item/type snapshot. A failed or lazy type makes the
//! transaction ineligible for restore before the temporary text is written.
use objc2::{
    msg_send,
    rc::autoreleasepool,
    runtime::{AnyClass, AnyObject, Bool},
};
use std::ffi::{c_void, CStr, CString};

const LIMIT: usize = 32 * 1024 * 1024;
const MAX_ITEMS: usize = 64;
const MAX_TYPES: usize = 64;
const STRING_TYPE: &str = "public.utf8-plain-text";

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Snapshot(Vec<Vec<(String, Vec<u8>)>>);

unsafe fn board() -> Option<*mut AnyObject> {
    let value: *mut AnyObject = msg_send![AnyClass::get("NSPasteboard")?, generalPasteboard];
    (!value.is_null()).then_some(value)
}

unsafe fn count(board: *mut AnyObject) -> u64 {
    let value: isize = msg_send![board, changeCount];
    value as u64
}

pub(super) fn available() -> bool {
    autoreleasepool(|_| unsafe { board().is_some() })
}
pub(super) fn generation() -> Option<u64> {
    autoreleasepool(|_| unsafe { Some(count(board()?)) })
}

pub(super) fn capture() -> Option<(Snapshot, u64)> {
    autoreleasepool(|_| unsafe { capture_board(board()?) })
}

unsafe fn capture_board(board: *mut AnyObject) -> Option<(Snapshot, u64)> {
    let before = count(board);
    let items: *mut AnyObject = msg_send![board, pasteboardItems];
    if items.is_null() {
        return (count(board) == before).then_some((Snapshot(Vec::new()), before));
    }
    let item_count: usize = msg_send![items, count];
    if item_count > MAX_ITEMS {
        return None;
    }
    let mut saved = Vec::with_capacity(item_count);
    let mut total = 0usize;
    for i in 0..item_count {
        let item: *mut AnyObject = msg_send![items, objectAtIndex: i];
        if item.is_null() {
            return None;
        }
        let types: *mut AnyObject = msg_send![item, types];
        if types.is_null() {
            return None;
        }
        let type_count: usize = msg_send![types, count];
        if type_count == 0 || type_count > MAX_TYPES {
            return None;
        }
        let mut values = Vec::with_capacity(type_count);
        for j in 0..type_count {
            let kind: *mut AnyObject = msg_send![types, objectAtIndex: j];
            if kind.is_null() {
                return None;
            }
            let ptr: *const i8 = msg_send![kind, UTF8String];
            if ptr.is_null() {
                return None;
            }
            let name = CStr::from_ptr(ptr).to_str().ok()?;
            if name.len() > 1024 || name.to_ascii_lowercase().contains("promised") {
                return None;
            }
            let data: *mut AnyObject = msg_send![item, dataForType: kind];
            if data.is_null() {
                return None;
            }
            let length: usize = msg_send![data, length];
            total = total.checked_add(length)?.checked_add(name.len())?;
            if total > LIMIT {
                return None;
            }
            let bytes: *const c_void = msg_send![data, bytes];
            if length > 0 && bytes.is_null() {
                return None;
            }
            let bytes = if length == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(bytes.cast::<u8>(), length).to_vec()
            };
            values.push((name.to_owned(), bytes));
        }
        saved.push(values);
    }
    (count(board) == before).then_some((Snapshot(saved), before))
}

// Keep the temporary Objective-C objects inside the caller's autorelease pool.
unsafe fn prepare_items(snapshot: &Snapshot) -> Result<*mut AnyObject, String> {
    let array_class = AnyClass::get("NSMutableArray").ok_or("NSArray missing")?;
    let item_class = AnyClass::get("NSPasteboardItem").ok_or("NSPasteboardItem missing")?;
    let string_class = AnyClass::get("NSString").ok_or("NSString missing")?;
    let data_class = AnyClass::get("NSData").ok_or("NSData missing")?;
    let array: *mut AnyObject = msg_send![array_class, array];
    if array.is_null() {
        return Err("NSArray unavailable".into());
    }
    for values in &snapshot.0 {
        let item: *mut AnyObject = msg_send![item_class, new];
        if item.is_null() {
            return Err("NSPasteboardItem unavailable".into());
        }
        let _: *mut AnyObject = msg_send![item, autorelease];
        for (kind, bytes) in values {
            let kind = CString::new(kind.as_str()).map_err(|_| "Invalid pasteboard type")?;
            let ns_kind: *mut AnyObject =
                msg_send![string_class, stringWithUTF8String: kind.as_ptr()];
            let data: *mut AnyObject = msg_send![data_class, dataWithBytes: bytes.as_ptr().cast::<c_void>() length: bytes.len()];
            if ns_kind.is_null() || data.is_null() {
                return Err("Pasteboard data unavailable".into());
            }
            let ok: Bool = msg_send![item, setData: data forType: ns_kind];
            if !ok.as_bool() {
                return Err("Pasteboard item rejected type".into());
            }
        }
        let _: () = msg_send![array, addObject: item];
    }
    Ok(array)
}

unsafe fn write_items(
    board: *mut AnyObject,
    snapshot: &Snapshot,
    expected: Option<u64>,
) -> Result<(), (String, Option<u64>)> {
    let prepared = prepare_items(snapshot).map_err(|error| (error, None))?;
    if expected.is_some_and(|id| id != count(board)) {
        return Err(("Pasteboard changed before replacement".into(), None));
    }
    let cleared: isize = msg_send![board, clearContents];
    if cleared < 0 {
        return Err(("clearContents failed".into(), None));
    }
    if !snapshot.0.is_empty() {
        if count(board) != cleared as u64 {
            return Err(("Pasteboard changed after clear".into(), None));
        }
        let ok: Bool = msg_send![board, writeObjects: prepared];
        if !ok.as_bool() {
            return Err(("writeObjects failed".into(), Some(cleared as u64)));
        }
    }
    Ok(())
}

pub(super) fn write_text(
    text: &str,
    _temporary: bool,
    expected: Option<u64>,
    rollback: Option<&Snapshot>,
) -> Result<(u64, bool), String> {
    autoreleasepool(|_| unsafe {
        write_text_board(
            board().ok_or("Pasteboard unavailable")?,
            text,
            expected,
            rollback,
        )
    })
}

unsafe fn write_text_board(
    board: *mut AnyObject,
    text: &str,
    expected: Option<u64>,
    rollback: Option<&Snapshot>,
) -> Result<(u64, bool), String> {
    if expected.is_some_and(|id| id != count(board)) {
        return Err("Pasteboard changed before temporary paste".into());
    }
    let snapshot = Snapshot(vec![vec![(
        STRING_TYPE.to_owned(),
        text.as_bytes().to_vec(),
    )]]);
    if let Err((error, touched)) = write_items(board, &snapshot, expected) {
        if let (Some(owned_generation), Some(original)) = (touched, rollback) {
            let _ = write_items(board, original, Some(owned_generation));
        }
        return Err(error);
    }
    Ok((count(board), expected.is_some()))
}

pub(super) fn restore(snapshot: &Snapshot, expected: u64) -> Result<(), String> {
    autoreleasepool(|_| unsafe {
        restore_board(board().ok_or("Pasteboard unavailable")?, snapshot, expected)
    })
}

unsafe fn restore_board(
    board: *mut AnyObject,
    snapshot: &Snapshot,
    expected: u64,
) -> Result<(), String> {
    if count(board) != expected {
        return Err("Pasteboard changed after temporary paste".into());
    }
    write_items(board, snapshot, Some(expected)).map_err(|(error, _)| error)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct PrivateBoard(*mut AnyObject);
    impl Drop for PrivateBoard {
        fn drop(&mut self) {
            autoreleasepool(|_| unsafe {
                let _: () = msg_send![self.0, releaseGlobally];
            });
        }
    }

    #[test]
    fn named_pasteboard_roundtrips_multiple_items_and_types() {
        autoreleasepool(|_| unsafe {
            let board: *mut AnyObject = msg_send![
                AnyClass::get("NSPasteboard").unwrap(),
                pasteboardWithUniqueName
            ];
            assert!(!board.is_null());
            let _release = PrivateBoard(board);
            let original = Snapshot(vec![
                vec![
                    (STRING_TYPE.into(), b"hello".to_vec()),
                    (
                        "com.ultrastt.clipboard.test.binary".into(),
                        vec![0, 1, 2, 255],
                    ),
                ],
                vec![(STRING_TYPE.into(), b"second".to_vec())],
            ]);
            assert!(write_items(board, &original, None).is_ok());
            let (saved, before) = capture_board(board).expect("capture named board");
            assert_eq!(saved, original);
            assert!(write_text_board(board, "temporary", Some(before), Some(&saved)).is_ok());
            let first_temporary = count(board);
            assert_ne!(first_temporary, before);
            assert!(
                write_text_board(board, "temporary", Some(first_temporary), Some(&saved)).is_ok()
            );
            assert_ne!(count(board), first_temporary);
            assert!(restore_board(board, &saved, first_temporary).is_err());
            assert!(restore_board(board, &saved, count(board)).is_ok());
            assert_eq!(capture_board(board).unwrap().0, original);
        });
    }
}
