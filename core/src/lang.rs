//! Мови програми.
//!
//! Тексти в коді англійською, переклади лежать у `lang/<мова>/LC_MESSAGES/rbx-ui.po`.
//! Ті самі файли читає і Slint, тому кожен текст перекладається один раз.
//!
//! * `tr!("Save")` дає переклад, `tr!("Closed {}.", name)` ще й підставляє значення;
//! * `tr!("page" => "Launch")` розрізняє однакові англійські слова з різним перекладом;
//! * `trn!("{} window", "{} windows", n)` вибирає форму за числом;
//! * `mark!("Glass")` лише позначає текст для сталих: перекладає його `lang::tr` під час показу.

use std::collections::HashMap;
use std::fmt::{Display, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

/// Мова: код для налаштувань, її власна назва і файл перекладу.
pub struct Language {
    pub code: &'static str,
    pub name: &'static str,
    file: &'static str,
}

/// Усі мови. Перша стоїть за замовчуванням, її тексти записані в самому коді.
pub const ALL: [Language; 5] = [
    Language { code: "en", name: "English", file: "" },
    Language { code: "es", name: "Español", file: include_str!("../../lang/es/LC_MESSAGES/rbx-ui.po") },
    Language { code: "pt", name: "Português", file: include_str!("../../lang/pt/LC_MESSAGES/rbx-ui.po") },
    Language { code: "ru", name: "Русский", file: include_str!("../../lang/ru/LC_MESSAGES/rbx-ui.po") },
    Language { code: "uk", name: "Українська", file: include_str!("../../lang/uk/LC_MESSAGES/rbx-ui.po") },
];

static NOW: AtomicUsize = AtomicUsize::new(0);

/// Вмикає мову за кодом. Невідомий код означає англійську.
pub fn set(code: &str) {
    NOW.store(index(code), Ordering::Relaxed);
}

/// Номер мови у списку.
pub fn index(code: &str) -> usize {
    ALL.iter().position(|l| l.code == code).unwrap_or(0)
}

/// Код мови, якою програма говорить зараз.
pub fn code() -> &'static str {
    ALL[NOW.load(Ordering::Relaxed)].code
}

/// Переклад тексту, позначеного через `mark!`. Якщо перекладу немає, лишається сам текст.
pub fn tr(text: &'static str) -> &'static str {
    find("", text)
}

/// Переклад тексту, який записали раніше. Чужий текст (скажімо, помилка від Roblox) лишається, яким був.
pub fn show(text: &str) -> &str {
    catalog().get(&("", text)).map_or(text, |forms| forms[0])
}

/// Переклад тексту з уточненням, про що він.
pub fn find(context: &'static str, text: &'static str) -> &'static str {
    catalog().get(&(context, text)).map_or(text, |forms| forms[0])
}

/// Форма тексту для числа: «1 вікно», «2 вікна», «5 вікон».
pub fn find_many(one: &'static str, many: &'static str, n: usize) -> &'static str {
    match catalog().get(&("", one)) {
        Some(forms) => forms[form(code(), n).min(forms.len() - 1)],
        None => if n == 1 { one } else { many },
    }
}

/// Номер форми множини, такий самий, як у заголовках файлів перекладу.
fn form(code: &str, n: usize) -> usize {
    match (code, n % 10, n % 100) {
        ("pt", ..) => (n > 1) as usize,
        ("en" | "es", ..) => (n != 1) as usize,
        (_, _, 11..=14) => 2,
        (_, 1, _) => 0,
        (_, 2..=4, _) => 1,
        _ => 2,
    }
}

/// Скільки в тексті місць для значень. Рахується під час збирання: `tr!` звіряє їх із кількістю значень.
pub const fn holes(text: &str) -> usize {
    let (bytes, mut i, mut n) = (text.as_bytes(), 0, 0);
    while i < bytes.len() {
        n += (bytes[i] == b'{') as usize;
        i += 1;
    }
    n
}

/// Підставляє значення: `{}` по черзі, `{0}` за номером (порядок слів у мов різний).
pub fn fill(text: &str, values: &[&dyn Display]) -> String {
    let (mut out, mut rest, mut next) = (String::with_capacity(text.len() + 16), text, 0);
    while let Some((before, after)) = rest.split_once('{') {
        let Some((number, tail)) = after.split_once('}') else { break };
        out.push_str(before);
        if let Some(value) = values.get(number.parse().unwrap_or(next)) {
            let _ = write!(out, "{value}");
        }
        next += number.is_empty() as usize;
        rest = tail;
    }
    out.push_str(rest);
    out
}

type Catalog = HashMap<(&'static str, &'static str), Vec<&'static str>>;

/// Переклади теперішньої мови. Файл розбирається один раз, коли мову ввімкнули вперше.
fn catalog() -> &'static Catalog {
    static READY: [OnceLock<Catalog>; ALL.len()] = [const { OnceLock::new() }; ALL.len()];
    let now = NOW.load(Ordering::Relaxed);
    READY[now].get_or_init(|| read(ALL[now].file))
}

/// Розбирає файл перекладу у форматі gettext.
fn read(file: &'static str) -> Catalog {
    let mut out = Catalog::new();
    // Усе, що зібрано для запису: уточнення, текст, форми перекладу.
    let (mut context, mut id, mut forms, mut last) = (String::new(), String::new(), Vec::<String>::new(), "");
    let mut save = |context: &mut String, id: &mut String, forms: &mut Vec<String>| {
        if !id.is_empty() && forms.iter().any(|f| !f.is_empty()) {
            let forms = forms.drain(..).map(keep).collect();
            out.insert((keep(std::mem::take(context)), keep(std::mem::take(id))), forms);
        }
        context.clear();
        id.clear();
        forms.clear();
    };
    for line in file.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let (word, text) = match line.split_once(char::is_whitespace) {
            Some((word, text)) if !line.starts_with('"') => (word, text.trim()),
            _ => ("", line),
        };
        // Новий запис починається з уточнення або, коли його немає, з тексту.
        if word == "msgctxt" || (word == "msgid" && last != "msgctxt") {
            save(&mut context, &mut id, &mut forms);
        }
        if !word.is_empty() {
            last = word;
        }
        let text = unquote(text);
        match last {
            "msgctxt" => context.push_str(&text),
            "msgid" => id.push_str(&text),
            "msgid_plural" => {}
            _ => {
                if !word.is_empty() {
                    forms.push(String::new());
                }
                if let Some(form) = forms.last_mut() {
                    form.push_str(&text);
                }
            }
        }
    }
    save(&mut context, &mut id, &mut forms);
    out
}

/// Текст перекладу живе, доки працює програма.
fn keep(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

/// Знімає лапки й розкриває `\n`, `\"` та `\\`.
fn unquote(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.strip_prefix('"').and_then(|t| t.strip_suffix('"')).unwrap_or(text).chars();
    while let Some(c) = chars.next() {
        out.push(match (c, if c == '\\' { chars.next() } else { None }) {
            (_, Some('n')) => '\n',
            (_, Some(other)) => other,
            _ => c,
        });
    }
    out
}

/// Переклад тексту: `tr!("Save")`, `tr!("Closed {}.", name)`, `tr!("page" => "Launch")`.
#[macro_export]
macro_rules! tr {
    ($context:literal => $text:literal) => { $crate::lang::find($context, $text) };
    ($text:literal) => { $crate::lang::find("", $text) };
    ($text:literal, $($value:expr),+ $(,)?) => {{
        const { assert!($crate::lang::holes($text) == [$(stringify!($value)),+].len(), "місць для значень не стільки, скільки самих значень") };
        $crate::lang::fill($crate::lang::find("", $text), &[$(&$value as &dyn ::std::fmt::Display),+])
    }};
}

/// Переклад із числом: форму вибирає перше значення.
#[macro_export]
macro_rules! trn {
    ($one:literal, $many:literal, $n:expr $(, $value:expr)* $(,)?) => {{
        let n: usize = $n;
        $crate::lang::fill($crate::lang::find_many($one, $many, n), &[&n as &dyn ::std::fmt::Display $(, &$value as &dyn ::std::fmt::Display)*])
    }};
}

/// Позначає текст для перекладу там, де викликати нічого не можна: у сталих.
#[macro_export]
macro_rules! mark {
    ($text:literal) => { $text };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_go_into_their_places() {
        assert_eq!(fill("Closed {}: {} MB", &[&"a{}b", &5]), "Closed a{}b: 5 MB");
        assert_eq!(fill("{1} з {0}", &[&1, &2]), "2 з 1");
        assert_eq!(fill("нічого", &[]), "нічого");
        assert_eq!(fill("зайве {", &[&1]), "зайве {");
    }

    #[test]
    fn a_catalog_file_is_read() {
        let file = "msgid \"\"\nmsgstr \"\"\n\"Language: uk\\n\"\n\n#: a.rs\nmsgid \"One\\n\\\"two\\\"\"\nmsgstr \"Раз\\n\"\n\"«два»\"\n\n\
                    msgctxt \"page\"\nmsgid \"Launch\"\nmsgstr \"Запуск\"\n\nmsgid \"Launch\"\nmsgstr \"Запустити\"\n\n\
                    msgid \"{} window\"\nmsgid_plural \"{} windows\"\nmsgstr[0] \"{} вікно\"\nmsgstr[1] \"{} вікна\"\nmsgstr[2] \"{} вікон\"\n\n\
                    msgid \"Later\"\nmsgstr \"\"\n";
        let ready = read(file);
        assert_eq!(ready[&("", "One\n\"two\"")], ["Раз\n«два»"]);
        assert_eq!(ready[&("page", "Launch")], ["Запуск"]);
        assert_eq!(ready[&("", "Launch")], ["Запустити"]);
        assert_eq!(ready[&("", "{} window")], ["{} вікно", "{} вікна", "{} вікон"]);
        assert_eq!(ready.len(), 4, "порожній переклад не рахується: лишиться англійський текст");
    }

    #[test]
    fn number_forms() {
        let forms = |code| [0, 1, 2, 5, 11, 21, 22, 112].map(|n| form(code, n));
        assert_eq!(forms("uk"), [2, 0, 1, 2, 2, 0, 1, 2]);
        assert_eq!(forms("en"), [1, 0, 1, 1, 1, 1, 1, 1]);
        assert_eq!(forms("pt"), [0, 0, 1, 1, 1, 1, 1, 1]);
    }

    /// Кожна мова перекладає ті самі тексти, і місця для значень ніде не загубилися.
    #[test]
    fn every_language_is_complete() {
        let all: Vec<_> = ALL[1..].iter().map(|l| (l.code, read(l.file))).collect();
        assert!(all[0].1.len() > 600);
        for (code, catalog) in &all {
            for key in all.iter().flat_map(|(_, c)| c.keys()) {
                let forms = catalog.get(key).unwrap_or_else(|| panic!("{code}: немає перекладу для {key:?}"));
                for text in forms {
                    assert_eq!(holes(text), holes(key.1), "{code}: {text}");
                    assert_eq!(text.matches('\n').count(), key.1.matches('\n').count(), "{code}: {text}");
                }
            }
        }
    }
}
