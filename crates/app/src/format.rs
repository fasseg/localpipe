//! Numbers as people read them.

/// Decimal units, as file managers and download pages show them.
pub fn bytes(bytes: u64) -> String {
    match bytes {
        0..1_000_000 => format!("{} kB", bytes / 1_000),
        1_000_000..1_000_000_000 => format!("{} MB", bytes / 1_000_000),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}

/// Text from outside in one line of at most `limit` characters, without anything invisible that
/// could change how the text around it is shown.
pub fn plain(text: &str, limit: usize) -> String {
    let hidden = |c: char| matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    let mut line = String::new();
    // Reading a bit more than needed is enough, however long the text is.
    for word in text.split(|c: char| c.is_whitespace() || c.is_control()) {
        if line.chars().count() > limit {
            break;
        }
        if !line.is_empty() && !word.is_empty() {
            line.push(' ');
        }
        line.extend(word.chars().filter(|c| !hidden(*c)).take(limit + 1));
    }
    match line.char_indices().nth(limit) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line,
    }
}

/// "50 000"
pub fn whole(number: i64) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            // Does not break at the end of a line.
            text.push('\u{a0}');
        }
        text.push(digit);
    }
    text
}

/// Like "12.4k", for numbers where only the magnitude matters.
pub fn count(number: u64) -> String {
    match number {
        0..1_000 => number.to_string(),
        1_000..1_000_000 => format!("{:.1}k", number as f64 / 1e3),
        _ => format!("{:.1}M", number as f64 / 1e6),
    }
}

/// Metres with the digits that matter: "1.0", "0.67" or "0.025".
pub fn metres(metres: f64) -> String {
    let text = if metres < 0.1 { format!("{metres:.3}") } else { format!("{metres:.2}") };
    let short = text.trim_end_matches('0');
    if short.ends_with('.') { format!("{short}0") } else { short.to_owned() }
}

/// Local date and time, for example "2026-12-22 18:05".
pub fn date(unix_seconds: i64) -> String {
    // SAFETY: both pointers are valid for the call, and all-zero is a valid `tm`.
    let date = unsafe {
        let mut date: libc::tm = std::mem::zeroed();
        libc::localtime_r(&unix_seconds, &mut date);
        date
    };
    let (year, month) = (date.tm_year + 1900, date.tm_mon + 1);
    format!("{year:04}-{month:02}-{:02} {:02}:{:02}", date.tm_mday, date.tm_hour, date.tm_min)
}

/// Binary gigabytes, as graphics cards are sold.
pub fn gib(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / f64::from(1 << 30))
}

pub fn duration(seconds: i64) -> String {
    match seconds.max(0) {
        s @ 0..60 => format!("{s} s"),
        s @ 60..3600 => format!("{} min {:02} s", s / 60, s % 60),
        s => format!("{} h {:02} min", s / 3600, s % 3600 / 60),
    }
}

pub fn time_left(done: u64, total: u64, bytes_per_second: u64) -> String {
    match total.saturating_sub(done).checked_div(bytes_per_second) {
        Some(seconds) => remaining(seconds),
        None => "calculating the remaining time".into(),
    }
}

/// Rough on purpose: a countdown that jumps by seconds is distracting.
pub fn remaining(seconds: u64) -> String {
    match seconds {
        0..60 => "less than a minute left".into(),
        60..3600 => format!("about {} min left", seconds.div_ceil(60)),
        _ => format!("about {} h {:02} min left", seconds / 3600, seconds % 3600 / 60),
    }
}

/// "about 13 min", for something that has not begun.
pub fn about(seconds: f32) -> String {
    match (seconds / 60.0) as u32 {
        minutes @ 0..60 => format!("about {} min", minutes.max(1)),
        minutes => format!("about {} h {:02} min", minutes / 60, minutes % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_from_outside_is_bounded_and_harmless() {
        assert_eq!(plain("  a\n\n b\u{202e}c\u{7} ", 20), "a bc");
        assert_eq!(plain("ääää ääää", 6), "ääää ä…");
        assert_eq!(plain(&"x".repeat(5_000_000), 10), "xxxxxxxxxx…");
    }

    #[test]
    fn values_are_short_and_readable() {
        assert_eq!(bytes(12_168_299_735), "12.2 GB");
        assert_eq!(bytes(444_473_596), "444 MB");
        assert_eq!(gib(16 << 30), "16.0");
        assert_eq!(duration(9), "9 s");
        assert_eq!(duration(75), "1 min 15 s");
        assert_eq!(duration(3_700), "1 h 01 min");
        assert_eq!(remaining(61), "about 2 min left");
        assert_eq!((count(87), count(12_430)), ("87".into(), "12.4k".into()));
        assert_eq!(date(0).len(), 16);
        assert_eq!(time_left(0, 5, 0), "calculating the remaining time");
    }
}
