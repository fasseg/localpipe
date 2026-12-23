//! Names and sizes as they are typed.

use std::ops::RangeInclusive;

use lp_core::asset::file_name;

pub const NAME_LENGTH: usize = 40;

/// Only what a file name can keep.
pub fn name(text: &str) -> String {
    let allowed = |c: &char| c.is_ascii_alphanumeric() || matches!(c, '_' | ' ' | '-');
    text.chars().filter(allowed).take(NAME_LENGTH).collect()
}

/// The name of the files, which is `other` as long as nothing usable is typed.
pub fn file(text: &str, other: &str) -> String {
    let is_usable = text.contains(|c: char| c.is_ascii_alphanumeric());
    file_name(if is_usable { text } else { other })
}

/// Only what belongs in a number of metres.
pub fn typed(text: &str) -> String {
    text.chars().filter(|c| c.is_ascii_digit() || matches!(c, '.' | ',')).take(8).collect()
}

/// `None` if it is no number or outside of `range`.
pub fn parse(text: &str, range: RangeInclusive<f64>) -> Option<f64> {
    text.replace(',', ".").parse().ok().filter(|value| range.contains(value))
}
