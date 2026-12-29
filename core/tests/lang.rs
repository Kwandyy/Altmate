//! Переклади не відстають від коду, а числа виглядають так, як звикли в кожній мові.

use std::fs;
use std::path::{Path, PathBuf};

use rbx_core::text::{ago, date_format, number, tenth};
use rbx_core::{lang, tr, trn};

/// Усі файли з текстами програми.
fn sources() -> Vec<PathBuf> {
    fn walk(folder: &Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs" || e == "slint") {
                out.push(path);
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut out = vec![];
    ["core/src", "app/src", "ui/slint"].iter().for_each(|folder| walk(&root.join(folder), &mut out));
    out.retain(|p| !p.ends_with("lang.rs"));
    out
}

/// Рядок у лапках на початку тексту і те, що після нього.
fn quoted(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start().strip_prefix('"')?;
    let mut escaped = false;
    let end = text.find(|c| {
        let done = c == '"' && !escaped;
        escaped = c == '\\' && !escaped;
        done
    })?;
    Some((&text[..end], &text[end + 1..]))
}

/// Тексти, позначені в коді для перекладу: уточнення і сам текст.
fn texts(code: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    for mark in ["tr!(", "trn!(", "mark!(", "@tr("] {
        for (at, _) in code.match_indices(mark) {
            let word_before = code[..at].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_');
            let Some((first, rest)) = quoted(&code[at + mark.len()..]).filter(|_| !word_before) else { continue };
            let second = rest.trim_start().strip_prefix("=>").and_then(quoted);
            out.push(match second {
                Some((text, _)) => (first.to_owned(), text.to_owned()),
                None => (String::new(), first.to_owned()),
            });
        }
    }
    out
}

#[test]
fn every_text_in_the_code_is_translated() {
    let mut count = 0;
    for file in sources() {
        for (context, text) in texts(&fs::read_to_string(&file).unwrap()) {
            count += 1;
            let text = text.replace("\\u{a0}", "\u{a0}");
            let entry = if context.is_empty() { format!("msgid \"{text}\"\n") } else { format!("msgctxt \"{context}\"\nmsgid \"{text}\"\n") };
            for language in &lang::ALL[1..] {
                let catalog = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../lang/{}/LC_MESSAGES/rbx-ui.po", language.code));
                assert!(fs::read_to_string(catalog).unwrap().replace("\r\n", "\n").contains(&entry), "{}: немає перекладу для «{text}» ({})", language.code, file.display());
            }
        }
    }
    assert!(count > 700, "знайдено лише {count}");
}

/// Мова одна на всю програму, тому всі вони перевіряються по черзі в одному тесті.
#[test]
fn each_language_speaks_its_own_way() {
    let day = std::time::Duration::from_secs(3 * 24 * 3600);
    let say = |code: &str| {
        lang::set(code);
        [tr!("Save").to_owned(), tr!("Closed {}: it was using {} MB.", "Bot", number(12_345)), trn!("Anti-AFK worked in {} window.", "Anti-AFK worked in {} windows.", 2), tenth(1.25), ago(day)]
    };
    assert_eq!(say("en"), ["Save", "Closed Bot: it was using 12,345 MB.", "Anti-AFK worked in 2 windows.", "1.3", "3 days ago"]);
    assert_eq!(say("es"), ["Guardar", "Se cerró Bot: usaba 12\u{a0}345 MB.", "El anti-AFK funcionó en 2 ventanas.", "1,3", "hace 3 días"]);
    assert_eq!(say("pt"), ["Salvar", "Bot foi fechada: usava 12.345 MB.", "O anti-AFK funcionou em 2 janelas.", "1,3", "há 3 dias"]);
    assert_eq!(say("ru"), ["Сохранить", "Закрыт Bot: занял 12\u{a0}345 МБ.", "Анти-АФК: сработал в 2 окнах.", "1,3", "3 дн. назад"]);
    assert_eq!(say("uk"), ["Зберегти", "Закрито Bot: зайняв 12\u{a0}345 МБ.", "Анти-АФК: спрацював у 2 вікнах.", "1,3", "3 дн. тому"]);
    assert_eq!(date_format(), "%d.%m.%Y");
    // Невідома мова й чужі слова нічого не ламають.
    assert_eq!(say("xx")[0], "Save");
    assert_eq!((lang::code(), lang::show("не з програми")), ("en", "не з програми"));
}
