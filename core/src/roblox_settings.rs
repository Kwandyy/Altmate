//! Власні налаштування Roblox (GlobalBasicSettings_N.xml): FPS, гучність, стартове вікно.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::models::AppSettings;
use crate::storage::replace;

const FPS: &str = "FramerateCap";
const FULLSCREEN: &str = "Fullscreen";
const MAXIMIZED: &str = "StartMaximized";
const START_WIDTH: &str = "StartScreenSize.X";
const START_HEIGHT: &str = "StartScreenSize.Y";

/// Найновіший файл налаштувань.
pub fn find_file(roblox_folder: &Path) -> Option<PathBuf> {
    let version = |path: &Path| path.file_name()?.to_str()?.strip_prefix("GlobalBasicSettings_")?.strip_suffix(".xml")?.parse::<u32>().ok();
    fs::read_dir(roblox_folder).ok()?.flatten().map(|f| f.path()).filter_map(|p| Some((version(&p)?, p))).max().map(|(_, p)| p)
}

/// Що записати перед запуском цього акаунта. Клієнт читає файл лише на старті, тому в кожного може бути своя межа FPS.
pub fn values(s: &AppSettings, user_id: i64) -> BTreeMap<String, String> {
    let mut values = BTreeMap::new();
    let mut set = |name: &str, value: String| {
        values.insert(name.to_owned(), value);
    };
    match s.fps_for(user_id) {
        0 if s.roblox_fps.is_empty() => {}
        0 => set(FPS, s.roblox_fps.clone()),
        fps => set(FPS, fps.to_string()),
    }
    if s.volume >= 0 {
        set("MasterVolume", (f64::from(s.volume) / 100.0).to_string());
    }
    if s.layout.has_size() {
        set(FULLSCREEN, "false".into());
        set(MAXIMIZED, "false".into());
        set(START_WIDTH, s.layout.width.to_string());
        set(START_HEIGHT, s.layout.height.to_string());
    } else {
        values.extend(s.roblox_window.clone());
    }
    values
}

/// Яке вікно Roblox відкриває зараз.
pub fn read_window(file: &Path) -> io::Result<BTreeMap<String, String>> {
    read(file, &[FULLSCREEN, MAXIMIZED, START_WIDTH, START_HEIGHT])
}

/// Яка межа FPS стоїть у Roblox зараз. Порожньо, якщо такого поля немає.
pub fn read_fps(file: &Path) -> io::Result<String> {
    Ok(read(file, &[FPS])?.remove(FPS).unwrap_or_default())
}

fn read(file: &Path, names: &[&str]) -> io::Result<BTreeMap<String, String>> {
    let text = fs::read_to_string(file)?;
    let mut found = BTreeMap::new();
    for (name, range) in fields(&text)? {
        if names.contains(&name.as_str()) {
            found.entry(name).or_insert_with(|| unescape(&text[range]));
        }
    }
    Ok(found)
}

/// Скільки значень знайдено. Невідомих полів не додаємо: Roblox міг змінити формат.
/// Решта файлу лишається такою, як її записав Roblox, до останнього символу.
pub fn apply(file: &Path, values: &BTreeMap<String, String>) -> io::Result<usize> {
    let text = fs::read_to_string(file)?;
    let (mut out, mut done, mut found) = (String::with_capacity(text.len()), 0, 0);
    for (name, range) in fields(&text)? {
        let Some(value) = values.get(&name) else { continue };
        found += 1;
        out.push_str(&text[done..range.start]);
        out.push_str(&escape(value));
        done = range.end;
    }
    out.push_str(&text[done..]);
    if out != text {
        replace(file, out.as_bytes())?;
    }
    Ok(found)
}

/// Місця всіх кінцевих значень у файлі разом із назвами.
/// Пара чисел записана вкладеними полями без власної назви, тому маємо StartScreenSize.X і StartScreenSize.Y.
fn fields(text: &str) -> io::Result<Vec<(String, Range<usize>)>> {
    struct Open<'a> {
        tag: &'a str,
        name: Option<String>,
        start: usize,
        leaf: bool,
    }
    let broken = || io::Error::new(io::ErrorKind::InvalidData, "the Roblox settings file makes no sense");
    let (mut open, mut out, mut at): (Vec<Open>, _, _) = (vec![], vec![], 0);
    while let Some(next) = text[at..].find('<') {
        let start = at + next;
        let rest = &text[start..];
        let special = [("<!--", "-->"), ("<![CDATA[", "]]>"), ("<?", "?>"), ("<!", ">")].into_iter().find(|(head, _)| rest.starts_with(head));
        if let Some((_, tail)) = special {
            at = start + rest.find(tail).ok_or_else(broken)? + tail.len();
            continue;
        }
        let end = start + tag_end(rest).ok_or_else(broken)?;
        at = end + 1;
        let inner = &text[start + 1..end];
        if let Some(tag) = inner.strip_prefix('/') {
            let node = open.pop().filter(|n| n.tag == tag.trim_end()).ok_or_else(broken)?;
            let pair = || Some(format!("{}.{}", open.last()?.name.as_ref()?, node.tag));
            if let (true, Some(name)) = (node.leaf, node.name.clone().or_else(pair)) {
                out.push((name, node.start..start));
            }
            continue;
        }
        if let Some(parent) = open.last_mut() {
            parent.leaf = false;
        }
        let tag = inner.split(|c: char| c.is_whitespace() || c == '/').next().filter(|t| !t.is_empty()).ok_or_else(broken)?;
        if !inner.ends_with('/') {
            open.push(Open { tag, name: attribute(inner, "name"), start: at, leaf: true });
        }
    }
    if open.is_empty() { Ok(out) } else { Err(broken()) }
}

/// Кінець тегу; знак «>» у лапках тег не закриває.
fn tag_end(text: &str) -> Option<usize> {
    let mut quote = None;
    text.char_indices().find_map(|(i, c)| match (quote, c) {
        (None, '>') => Some(i),
        (None, '"' | '\'') => {
            quote = Some(c);
            None
        }
        (Some(q), c) if q == c => {
            quote = None;
            None
        }
        _ => None,
    })
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    tag.match_indices(name).find_map(|(at, _)| {
        if !tag[..at].ends_with(char::is_whitespace) {
            return None;
        }
        let rest = tag[at + name.len()..].trim_start().strip_prefix('=')?.trim_start();
        let quote = rest.chars().next().filter(|c| "\"'".contains(*c))?;
        rest[1..].split_once(quote).map(|(value, _)| unescape(value))
    })
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}
