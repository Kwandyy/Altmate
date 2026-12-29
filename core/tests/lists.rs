use std::time::Duration;

use rbx_core::selection::Selection;
use rbx_core::text::{ago, clock, number, read_number, tenth};

const ROWS: [i64; 5] = [10, 20, 30, 40, 50];

fn many() -> Selection<i64> {
    Selection::new(true)
}

#[test]
fn click_chooses_one_row() {
    let mut s = many();
    s.press(&ROWS, 1, false, false);
    s.press(&ROWS, 3, false, false);
    assert_eq!(s.chosen(&ROWS), [40]);
}

#[test]
fn control_adds_and_removes_rows() {
    let mut s = many();
    s.press(&ROWS, 3, false, false);
    s.press(&ROWS, 0, true, false);
    assert_eq!(s.chosen(&ROWS), [10, 40], "порядок як у списку, а не як натискали");
    s.press(&ROWS, 3, true, false);
    assert_eq!(s.chosen(&ROWS), [10]);
}

#[test]
fn shift_chooses_everything_between() {
    let mut s = many();
    s.press(&ROWS, 3, false, false);
    s.press(&ROWS, 1, false, true);
    assert_eq!(s.chosen(&ROWS), [20, 30, 40]);
    s.press(&ROWS, 4, false, true);
    assert_eq!(s.chosen(&ROWS), [40, 50], "початок лишається там, де клацнули без Shift");
}

#[test]
fn shift_without_a_start_is_a_plain_click() {
    let mut s = many();
    s.press(&ROWS, 2, false, true);
    assert_eq!(s.chosen(&ROWS), [30]);
}

#[test]
fn single_list_ignores_control_and_shift() {
    let mut s = Selection::new(false);
    s.press(&ROWS, 0, false, false);
    s.press(&ROWS, 2, true, false);
    assert_eq!(s.chosen(&ROWS), [30]);
    s.press(&ROWS, 4, false, true);
    assert_eq!(s.chosen(&ROWS), [50]);
    assert_eq!(s.step(&ROWS, 0), None);
    assert_eq!(s.chosen(&ROWS), [50]);
}

#[test]
fn arrows_move_and_stop_at_the_ends() {
    let mut s = many();
    assert_eq!(s.step(&ROWS, 1), Some(0));
    assert_eq!(s.step(&ROWS, 1), Some(1));
    assert_eq!(s.step(&ROWS, -1), Some(0));
    assert_eq!(s.step(&ROWS, -1), Some(0));
    assert_eq!(s.chosen(&ROWS), [10]);
    assert_eq!(many().step(&ROWS, -1), Some(4));
    assert_eq!(many().step(&[], 1), None);
}

#[test]
fn select_all_takes_every_row() {
    let mut s = many();
    s.step(&ROWS, 0);
    assert_eq!(s.chosen(&ROWS), ROWS);
}

#[test]
fn rows_that_disappeared_are_forgotten() {
    let mut s = many();
    s.step(&ROWS, 0);
    s.keep(&ROWS[1..3]);
    assert_eq!(s.chosen(&ROWS), [20, 30]);
    s.press(&ROWS, 9, false, false);
    assert_eq!(s.chosen(&ROWS), [20, 30], "рядка з таким номером немає");
}

#[test]
fn numbers_read_like_ukrainian_text() {
    rbx_core::lang::set("uk");
    assert_eq!([0, 7, 999, 1000, 1_234_567, -4200].map(number), ["0", "7", "999", "1\u{a0}000", "1\u{a0}234\u{a0}567", "-4\u{a0}200"]);
    assert_eq!([0.0, 12.34, 99.96].map(tenth), ["0,0", "12,3", "100,0"]);
}

#[test]
fn time_reads_like_a_clock() {
    rbx_core::lang::set("uk");
    let at = Duration::from_secs;
    assert_eq!(clock(at(3725), true), "1:02:05");
    assert_eq!(clock(at(65), false), "1:05");
    assert_eq!([20, 60, 3599, 3600, 86399, 86400 * 3].map(|s| ago(at(s))), ["щойно", "1 хв тому", "59 хв тому", "1 год тому", "23 год тому", "3 дн. тому"]);
}

#[test]
fn typed_numbers_may_have_a_comma_or_a_dot() {
    assert_eq!(["1,5", "1.5", " 1 200 ", "-1", "", "abc", "inf"].map(read_number), [Some(1.5), Some(1.5), Some(1200.0), Some(-1.0), None, None, None]);
}

#[test]
fn words_follow_their_number() {
}

#[test]
fn zero_has_no_minus() {
    rbx_core::lang::set("uk");
    assert_eq!(rbx_core::text::tenth(-0.0), "0,0");
    assert_eq!(rbx_core::text::tenth(-0.04), "0,0");
    assert_eq!(rbx_core::text::tenth(12.46), "12,5");
    assert_eq!(rbx_core::text::tenth(-1.25), "-1,3");
}
