//! WASM FFI (target: wasm32-unknown-unknown).
//!
//! Java (Minecraft plugins via a WASM runtime such as Chicory) and JavaScript
//! hosts drive the editor through linear memory:
//!
//! 1. `ptr = ked_alloc(len)`            — allocate a command buffer
//! 2. write the UTF-8 command into `ptr`
//! 3. `n = ked_command(ptr, len)`       — execute, `n` = output byte length
//! 4. read `n` bytes from `ked_output_ptr()`
//! 5. `ked_free(ptr, len)`              — optional
//!
//! The protocol is identical to the CLI pipe protocol: one command per call.

use crate::core::{Editor, Lang, VERSION};
use std::cell::RefCell;

thread_local! {
    static ED: RefCell<Editor> = RefCell::new(Editor::new());
    static OUT: RefCell<Vec<u8>> = RefCell::new(Vec::new());
    static SAVE: RefCell<Vec<u8>> = RefCell::new(Vec::new());
}

fn read_str(ptr: *const u8, len: usize) -> String {
    if ptr.is_null() || len == 0 {
        return String::new();
    }
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    String::from_utf8_lossy(bytes).into_owned()
}

/// Reset the editor to an empty state.
#[no_mangle]
pub extern "C" fn ked_new() {
    ED.with(|e| *e.borrow_mut() = Editor::new());
}

/// Set the initial file content (UTF-8).
#[no_mangle]
pub extern "C" fn ked_load(ptr: *const u8, len: usize) {
    let s = read_str(ptr, len);
    ED.with(|e| e.borrow_mut().load_str(&s));
}

/// Execute one command. Returns the number of output bytes (read via ked_output_ptr).
#[no_mangle]
pub extern "C" fn ked_command(ptr: *const u8, len: usize) -> usize {
    let s = read_str(ptr, len);
    let out = ED.with(|e| e.borrow_mut().execute(&s));
    OUT.with(|o| {
        let mut b = o.borrow_mut();
        b.clear();
        b.extend_from_slice(out.as_bytes());
        b.len()
    })
}

/// Pointer to the output of the last ked_command call.
#[no_mangle]
pub extern "C" fn ked_output_ptr() -> *const u8 {
    OUT.with(|o| o.borrow().as_ptr())
}

/// Prepare the current buffer for export; returns its byte length.
#[no_mangle]
pub extern "C" fn ked_save_len() -> usize {
    let bytes = ED.with(|e| e.borrow().content().into_bytes());
    SAVE.with(|s| {
        let mut b = s.borrow_mut();
        *b = bytes;
        b.len()
    })
}

/// Pointer to the buffer prepared by ked_save_len.
#[no_mangle]
pub extern "C" fn ked_save_ptr() -> *const u8 {
    SAVE.with(|s| s.borrow().as_ptr())
}

/// 1 if there are unsaved changes, else 0.
#[no_mangle]
pub extern "C" fn ked_dirty() -> u32 {
    ED.with(|e| if e.borrow().is_dirty() { 1 } else { 0 })
}

/// Current UI language: 0 = ja, 1 = en.
#[no_mangle]
pub extern "C" fn ked_lang() -> u32 {
    ED.with(|e| match e.borrow().config().lang {
        Lang::Ja => 0,
        Lang::En => 1,
    })
}

/// Allocate a buffer the host can write a command (or file content) into.
#[no_mangle]
pub extern "C" fn ked_alloc(len: usize) -> *mut u8 {
    unsafe { std::alloc::alloc(std::alloc::Layout::from_size_align(len.max(1), 1).unwrap()) }
}

/// Free a buffer previously returned by ked_alloc.
#[no_mangle]
pub extern "C" fn ked_free(ptr: *mut u8, len: usize) {
    if ptr.is_null() {
        return;
    }
    unsafe {
        std::alloc::dealloc(
            ptr,
            std::alloc::Layout::from_size_align(len.max(1), 1).unwrap(),
        )
    }
}

/// Version string (UTF-8), read `ked_version_len()` bytes.
#[no_mangle]
pub extern "C" fn ked_version_ptr() -> *const u8 {
    VERSION.as_ptr()
}

#[no_mangle]
pub extern "C" fn ked_version_len() -> usize {
    VERSION.len()
}
