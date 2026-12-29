//! Стандартні вікна Windows: відкрити файл, зберегти файл, вибрати колір.

use rbx_core::lang;
use std::path::PathBuf;
use std::ptr::null;

use windows_sys::Win32::Foundation::COLORREF;
use windows_sys::Win32::UI::Controls::Dialogs::*;

use super::clients::{handle, Window};
use super::system::with_com;
use super::{narrow, wide};
use crate::tasks::work;

const MAX_NAME: usize = 200;

/// Який файл потрібен: пояснення та розширення без крапки.
#[derive(Clone, Copy)]
pub struct Kind {
    pub title: &'static str,
    pub extension: &'static str,
}

pub async fn open_file(owner: Window, kind: Kind) -> Option<PathBuf> {
    pick(owner, kind, None).await
}

pub async fn save_file(owner: Window, kind: Kind, name: String) -> Option<PathBuf> {
    pick(owner, kind, Some(name)).await
}

/// Вікно вибору працює в іншому потоці, тому програма за ним не завмирає.
async fn pick(owner: Window, kind: Kind, save_as: Option<String>) -> Option<PathBuf> {
    work(move || {
        let filter = wide(&format!("{}\0*.{}\0", lang::tr(kind.title), kind.extension));
        let extension = wide(kind.extension);
        let mut path = vec![0u16; 4096];
        // Назва макросу з чужого файлу може бути якою завгодно довгою.
        let start = wide(&save_as.iter().flat_map(|n| n.chars()).take(MAX_NAME).collect::<String>());
        path[..start.len()].copy_from_slice(&start);
        let mut info = OPENFILENAMEW {
            lStructSize: size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: handle(owner),
            lpstrFilter: filter.as_ptr(),
            lpstrFile: path.as_mut_ptr(),
            nMaxFile: path.len() as u32,
            lpstrDefExt: extension.as_ptr(),
            // Інакше робоча папка програми змінилася б на вибрану.
            Flags: OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | if save_as.is_some() { OFN_OVERWRITEPROMPT } else { OFN_FILEMUSTEXIST | OFN_HIDEREADONLY },
            ..Default::default()
        };
        let chosen = with_com(|| unsafe { if save_as.is_some() { GetSaveFileNameW(&mut info) } else { GetOpenFileNameW(&mut info) } } != 0);
        chosen.then(|| PathBuf::from(narrow(&path)))
    })
    .await
}

/// Кольори тут і в налаштуваннях записані як червоний, зелений, синій.
pub async fn pick_color(owner: Window, now: [u8; 3]) -> Option<[u8; 3]> {
    work(move || {
        let mut own: [COLORREF; 16] = [0x00FF_FFFF; 16];
        let mut info = CHOOSECOLORW {
            lStructSize: size_of::<CHOOSECOLORW>() as u32,
            hwndOwner: handle(owner),
            rgbResult: u32::from_le_bytes([now[0], now[1], now[2], 0]),
            lpCustColors: own.as_mut_ptr(),
            Flags: CC_RGBINIT | CC_FULLOPEN,
            lpTemplateName: null(),
            ..Default::default()
        };
        let [r, g, b, _] = if unsafe { ChooseColorW(&mut info) } != 0 { info.rgbResult.to_le_bytes() } else { return None };
        Some([r, g, b])
    })
    .await
}
