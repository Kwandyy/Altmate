//! Буфер обміну: щоб скопійований номер можна було вставити деінде.

use rbx_core::tr;
use std::ptr::null_mut;
use std::thread::sleep;
use std::time::Duration;

use windows_sys::Win32::Foundation::GlobalFree;
use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

use super::clients::{handle, Window};
use super::system::SystemError;
use super::wide;

const UNICODE_TEXT: u32 = 13;

pub fn set(owner: Window, text: &str) -> Result<(), SystemError> {
    let text = wide(text);
    unsafe {
        // Інша програма могла зайняти буфер на мить.
        let opened = (0..10).any(|attempt| {
            if attempt > 0 {
                sleep(Duration::from_millis(20));
            }
            OpenClipboard(handle(owner)) != 0
        });
        if !opened {
            return Err(SystemError(tr!("The clipboard is used by another app. Try again.")));
        }
        EmptyClipboard();
        let memory = GlobalAlloc(GMEM_MOVEABLE, size_of_val(text.as_slice()));
        let target = if memory.is_null() { null_mut() } else { GlobalLock(memory) };
        let mut done = false;
        if !target.is_null() {
            target.cast::<u16>().copy_from_nonoverlapping(text.as_ptr(), text.len());
            GlobalUnlock(memory);
            done = !SetClipboardData(UNICODE_TEXT, memory).is_null();
        }
        if !done && !memory.is_null() {
            GlobalFree(memory); // Windows не забрала пам'ять собі
        }
        CloseClipboard();
        if done { Ok(()) } else { Err(SystemError(tr!("Could not copy."))) }
    }
}
