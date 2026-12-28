//! Arabic tafqit (تفقيط) wording: cardinal numbers, Algerian amounts, areas, counts,
//! years and dates in words (with the digits), nominative/genitive — the pure linguistic
//! core of the reference Matn `letters.py`, shared by the field evaluator
//! (`\* MatnAmount` and friends, see `fields`) and by the engine's Matn commands
//! (`cmd/matn/letters.rs` parses values and delegates the wording here).
//!
//! Amounts are handled as integer hundredths (cents) so no floating point is involved
//! in the wording itself: `5888.64` is `588_864`.

/// The largest supported number (999 trillion), as in the reference.
pub const MAX_NUMBER: i64 = 999_999_999_999_999;

/// The default legal currency of an Algerian notarial act (the reference default).
pub const DEFAULT_CURRENCY: &str = "دينار جزائري";

fn ones_word(unit: i64) -> &'static str {
    match unit {
        0 => "صفر",
        1 => "واحد",
        2 => "اثنان",
        3 => "ثلاثة",
        4 => "أربعة",
        5 => "خمسة",
        6 => "ستة",
        7 => "سبعة",
        8 => "ثمانية",
        9 => "تسعة",
        _ => "",
    }
}
fn teen_word(n: i64, genitive: bool) -> &'static str {
    match n {
        10 => "عشرة",
        11 => "أحد عشر",
        // Genitive: اثني عشر (dual oblique) instead of اثنا عشر.
        12 if genitive => "اثني عشر",
        12 => "اثنا عشر",
        13 => "ثلاثة عشر",
        14 => "أربعة عشر",
        15 => "خمسة عشر",
        16 => "ستة عشر",
        17 => "سبعة عشر",
        18 => "ثمانية عشر",
        19 => "تسعة عشر",
        _ => "",
    }
}
fn tens_word(tens: i64) -> &'static str {
    match tens {
        20 => "عشرون",
        30 => "ثلاثون",
        40 => "أربعون",
        50 => "خمسون",
        60 => "ستون",
        70 => "سبعون",
        80 => "ثمانون",
        90 => "تسعون",
        _ => "",
    }
}
fn hundreds_word(hundreds: i64) -> &'static str {
    match hundreds {
        100 => "مائة",
        200 => "مائتان",
        300 => "ثلاثمائة",
        400 => "أربعمائة",
        500 => "خمسمائة",
        600 => "ستمائة",
        700 => "سبعمائة",
        800 => "ثمانمائة",
        900 => "تسعمائة",
        _ => "",
    }
}
fn month_word(month: u32) -> &'static str {
    match month {
        1 => "جانفي",
        2 => "فيفري",
        3 => "مارس",
        4 => "أفريل",
        5 => "ماي",
        6 => "جوان",
        7 => "جويلية",
        8 => "أوت",
        9 => "سبتمبر",
        10 => "أكتوبر",
        11 => "نوفمبر",
        12 => "ديسمبر",
        _ => "",
    }
}
fn day_ordinal(day: u32) -> &'static str {
    match day {
        1 => "الأول",
        2 => "الثاني",
        3 => "الثالث",
        4 => "الرابع",
        5 => "الخامس",
        6 => "السادس",
        7 => "السابع",
        8 => "الثامن",
        9 => "التاسع",
        10 => "العاشر",
        11 => "الحادي عشر",
        12 => "الثاني عشر",
        13 => "الثالث عشر",
        14 => "الرابع عشر",
        15 => "الخامس عشر",
        16 => "السادس عشر",
        17 => "السابع عشر",
        18 => "الثامن عشر",
        19 => "التاسع عشر",
        20 => "العشرون",
        21 => "الحادي والعشرون",
        22 => "الثاني والعشرون",
        23 => "الثالث والعشرون",
        24 => "الرابع والعشرون",
        25 => "الخامس والعشرون",
        26 => "السادس والعشرون",
        27 => "السابع والعشرون",
        28 => "الثامن والعشرون",
        29 => "التاسع والعشرون",
        30 => "الثلاثون",
        31 => "الحادي والثلاثون",
        _ => "",
    }
}
/// The word without its dual ending `ان`/`ون`, the stem the genitive `ين` attaches to
/// (`تريليونان` → `تريليون`, `عشرون` → `عشر`).
fn dual_stem(word: &str) -> String {
    word.chars().take(word.chars().count().saturating_sub(2)).collect()
}
/// A number in 1..=999 in words (the reference `_under_1000`).
fn under_1000(n: i64, genitive: bool) -> String {
    let mut parts: Vec<String> = Vec::new();
    let hundreds = (n / 100) * 100;
    if hundreds != 0 {
        // Genitive dual: مائتين instead of مائتان.
        parts.push(if hundreds == 200 && genitive { "مائتين".to_string() } else { hundreds_word(hundreds).to_string() });
    }
    let rest = n % 100;
    if rest != 0 {
        if (10..=19).contains(&rest) {
            parts.push(teen_word(rest, genitive).to_string());
        } else {
            let unit = rest % 10;
            let tens = (rest / 10) * 10;
            let mut words: Vec<String> = Vec::new();
            if unit != 0 {
                // Genitive dual: اثنين instead of اثنان.
                words.push(if unit == 2 && genitive { "اثنين".to_string() } else { ones_word(unit).to_string() });
            }
            if tens != 0 {
                words.push(if genitive { dual_stem(tens_word(tens)) + "ين" } else { tens_word(tens).to_string() });
            }
            parts.push(words.join(" و"));
        }
    }
    parts.join(" و")
}
/// A non-negative number up to [`MAX_NUMBER`] in words. Zero is `صفر`.
fn words_u64(mut rest: u64, genitive: bool) -> String {
    if rest == 0 {
        return "صفر".to_string();
    }
    let mut chunks: Vec<String> = Vec::new();
    for (scale, singular, dual, plural) in [
        (1_000_000_000_000u64, "تريليون", "تريليونان", "تريليونات"),
        (1_000_000_000u64, "مليار", "ملياران", "مليارات"),
        (1_000_000u64, "مليون", "مليونان", "ملايين"),
        (1_000u64, "ألف", "ألفان", "آلاف"),
    ] {
        let count = rest / scale;
        rest %= scale;
        if count == 1 {
            chunks.push(singular.to_string());
        } else if count == 2 {
            // Genitive dual: تريليونين instead of تريليونان.
            chunks.push(if genitive { dual_stem(dual) + "ين" } else { dual.to_string() });
        } else if count != 0 {
            let noun = if count <= 10 { plural } else { singular };
            chunks.push(format!("{} {}", under_1000(count as i64, genitive), noun));
        }
    }
    if rest != 0 {
        chunks.push(under_1000(rest as i64, genitive));
    }
    chunks.join(" و")
}
/// An integer with thousands separators and no padding (`120525`, `-5`).
fn fmt_int_commas(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let bytes = digits.as_bytes();
    let mut out = String::new();
    if n < 0 {
        out.push('-');
    }
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(*b as char);
    }
    out
}

/// Cardinal number to words, through 999 trillion. `with_numbers` appends the digits in
/// parentheses (`مائة وخمسة وعشرون (125)`), as the reference does.
pub fn number_words(n: i64, genitive: bool, with_numbers: bool) -> Result<String, String> {
    if n.unsigned_abs() > MAX_NUMBER as u64 {
        return Err("العدد يتجاوز الحد المدعوم للتفقيط".to_string());
    }
    let mut text = if n < 0 { format!("سالب {}", words_u64(n.unsigned_abs(), genitive)) } else { words_u64(n as u64, genitive) };
    if with_numbers {
        text += &format!(" ({})", fmt_int_commas(n));
    }
    Ok(text)
}

/// `5,888.64`, `2,000,000`, `1.5` — the reference `_fmt_amount` (trailing zeros stripped).
pub fn fmt_amount(cents: i64) -> String {
    let mut s = format!("{}.{:02}", fmt_int_commas(cents / 100), cents.rem_euclid(100));
    while s.ends_with('0') {
        s.pop();
    }
    while s.ends_with('.') {
        s.pop();
    }
    s
}

/// `1` → `دينار جزائري واحد`, `2` → `ديناران جزائريان`, `3` → `ثلاثة دنانير جزائرية`,
/// `11` → `أحد عشر دينار جزائري` — the reference `_currency_part`.
fn currency_part(n: i64, singular: &str, dual: &str, plural: &str, genitive: bool, dual_genitive: Option<&str>) -> String {
    if n == 1 {
        return format!("{singular} واحد");
    }
    if n == 2 {
        return if genitive { dual_genitive.unwrap_or(dual).to_string() } else { dual.to_string() };
    }
    let noun = if (3..=10).contains(&n) { plural } else { singular };
    format!("{} {}", words_u64(n as u64, genitive), noun)
}

/// An amount in hundredths to words (plus digits when asked): the reference
/// `amount_to_words` from an already-parsed value.
pub fn amount_words_cents(cents: i64, currency: &str, genitive: bool, with_numbers: bool) -> String {
    let dinars = cents / 100;
    let rem = cents.rem_euclid(100);
    let main = if currency == DEFAULT_CURRENCY {
        currency_part(dinars, "دينار جزائري", "ديناران جزائريان", "دنانير جزائرية", genitive, Some("دينارين جزائريين"))
    } else {
        // Unknown currencies keep the historical customization API: number words + the
        // currency name, no inferred grammatical forms.
        format!("{} {}", words_u64(dinars as u64, genitive), currency)
    };
    let mut parts: Vec<String> = Vec::new();
    if dinars != 0 || rem == 0 {
        parts.push(main);
    }
    if rem != 0 {
        parts.push(currency_part(rem, "سنتيم", "سنتيمان", "سنتيمات", genitive, Some("سنتيمين")));
    }
    let mut text = parts.join(" و");
    if with_numbers {
        let label = if currency == DEFAULT_CURRENCY { "دج" } else { currency };
        text += &format!(" ({} {})", fmt_amount(cents), label);
    }
    text
}

/// An area in hundredths to words: square metres, with hundredths as square decimetres
/// (1 m² = 100 dm²). The reference `area_to_words` from an already-parsed value.
pub fn area_words_cents(cents: i64, genitive: bool, with_numbers: bool) -> String {
    let metres = cents / 100;
    let decimetres = cents.rem_euclid(100);
    let mut parts: Vec<String> = Vec::new();
    if metres != 0 || decimetres == 0 {
        parts.push(currency_part(metres, "متر مربع", "متران مربعان", "أمتار مربعة", genitive, Some("مترين مربعين")));
    }
    if decimetres != 0 {
        parts.push(currency_part(decimetres, "ديسيمتر مربع", "ديسيمتران مربعان", "ديسيمترات مربعة", genitive, Some("ديسيمترين مربعين")));
    }
    let mut text = parts.join(" و");
    if with_numbers {
        text += &format!(" ({} م²)", fmt_amount(cents));
    }
    text
}

/// Whether `(year, month, day)` is a real Gregorian date. Calendar correctness is
/// `chrono`'s job (AGENTS.md rule 12: no hand-rolled calendar code).
fn chrono_valid_date(year: i32, month: u32, day: u32) -> bool {
    chrono::NaiveDate::from_ymd_opt(year, month, day).is_some()
}

/// `2026-12-18` (nom) → `الثامن عشر ديسمبر عام ألفان وستة وعشرون`; `with_numbers`
/// appends the ISO date in parentheses, as the reference `date_to_words` does.
pub fn date_words(year: i32, month: u32, day: u32, genitive: bool, with_numbers: bool) -> String {
    let mut day_text = day_ordinal(day).to_string();
    if genitive {
        day_text = day_text.replace("العشرون", "العشرين").replace("الثلاثون", "الثلاثين");
    }
    let mut text = format!("{} {} عام {}", day_text, month_word(month), words_u64(year as u64, genitive));
    if with_numbers {
        text += &format!(" ({:04}-{:02}-{:02})", year, month, day);
    }
    text
}

/// A year's cardinal words: `2026` → `ألفان وستة وعشرون` (the reference `year_to_words`).
pub fn year_words(year: i64, with_numbers: bool) -> String {
    let mut text = words_u64(year.unsigned_abs(), false);
    if year < 0 {
        text = format!("سالب {text}");
    }
    if with_numbers {
        text += &format!(" ({year})");
    }
    text
}

/// `الرابع مارس`: the ordinal day and the Algerian month name (the reference
/// `day_month_to_words`).
pub fn day_month_words(month: u32, day: u32) -> String {
    format!("{} {}", day_ordinal(day), month_word(month))
}

/// Whether `(year, month, day)` is a real Gregorian date in the supported range.
pub fn valid_date(year: i32, month: u32, day: u32) -> bool {
    (1..=9999).contains(&year) && chrono_valid_date(year, month, day)
}

/// A formula value as integer hundredths, when the value **is** an exact number of
/// hundredths.
///
/// The value arrives as an `f64` (Word table formulas are floating point), so an
/// exact-hundredth decimal like `5888.64` is only approximately representable:
/// accepted when `value * 100` lands within floating-point representation error of
/// a whole number of cents. A value that is genuinely not a whole number of
/// hundredths (`1.005`, a third of a dinar, the result of a division) is refused —
/// never silently rounded to a different amount of money. Callers keep the digits
/// in that case, and the Matn approval gate refuses the field outright, so the
/// spoken words can never disagree with the exact-cents `matn.setAmount` path by
/// rounding.
fn cents_from_value(value: f64) -> Option<i64> {
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    let scaled = value * 100.0;
    let cents = scaled.round();
    if (scaled - cents).abs() > scaled.abs() * f64::EPSILON * 8.0 + 1e-9 {
        return None;
    }
    if cents > MAX_NUMBER as f64 * 100.0 {
        return None;
    }
    Some(cents as i64)
}

/// A formula value as the `\* MatnAmount` field switch writes it: the Algerian amount
/// in words **with the digits** (`5888.64` → `خمسة آلاف … (5,888.64 دج)`), or `None`
/// outside its range (the caller keeps the digits).
pub fn amount_value_words(value: f64, genitive: bool) -> Option<String> {
    cents_from_value(value).map(|cents| amount_words_cents(cents, DEFAULT_CURRENCY, genitive, true))
}

/// A formula value as the `\* MatnArea` field switch writes it (square metres, with
/// the digits), or `None` outside its range.
pub fn area_value_words(value: f64, genitive: bool) -> Option<String> {
    cents_from_value(value).map(|cents| area_words_cents(cents, genitive, true))
}

/// A formula value as the `\* MatnCount` field switch writes it (a whole number in
/// words with the digits), or `None` for a fraction or an out-of-range value.
pub fn count_value_words(value: f64, genitive: bool) -> Option<String> {
    if !value.is_finite() || value.fract() != 0.0 || value.abs() > MAX_NUMBER as f64 {
        return None;
    }
    number_words(value as i64, genitive, true).ok()
}

/// A formula value as the `\* MatnYear` field switch writes it (the year in words
/// with the digits), or `None` for a fraction or an out-of-range value.
pub fn year_value_words(value: f64) -> Option<String> {
    if !value.is_finite() || value.fract() != 0.0 || value.abs() > MAX_NUMBER as f64 {
        return None;
    }
    Some(year_words(value as i64, true))
}

/// A formula value as the `\* MatnDate` field switch writes it: the value is the date
/// as `YYYYMMDD` (`20260304` → `الرابع مارس عام ألفان وستة وعشرون (2026-03-04)`), or
/// `None` when it is not a real date in that form.
pub fn date_value_words(value: f64, genitive: bool) -> Option<String> {
    if !value.is_finite() || value.fract() != 0.0 || !(0.0..=99_991_231.0).contains(&value) {
        return None;
    }
    let n = value as i64;
    let (year, month, day) = ((n / 10_000) as i32, ((n / 100) % 100) as u32, (n % 100) as u32);
    valid_date(year, month, day).then(|| date_words(year, month, day, genitive, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matn_tafqit_amount_words_with_digits() {
        assert_eq!(
            amount_value_words(5888.64, false).as_deref(),
            Some("خمسة آلاف وثمانمائة وثمانية وثمانون دينار جزائري وأربعة وستون سنتيم (5,888.64 دج)")
        );
        assert_eq!(amount_value_words(1.0, false).as_deref(), Some("دينار جزائري واحد (1 دج)"));
        assert_eq!(amount_value_words(-1.0, false), None);
        assert_eq!(amount_value_words(f64::NAN, false), None);
    }

    #[test]
    fn matn_tafqit_inexact_hundredths_are_refused_not_rounded() {
        // Money agreement (ADR-0002): a formula value that is not a whole number of
        // hundredths must never be silently rounded into different words.
        assert_eq!(amount_value_words(1.005, false), None, "1.005 is not a whole number of cents");
        assert_eq!(amount_value_words(2.675, false), None);
        assert_eq!(amount_value_words(10.0 / 3.0, false), None);
        assert_eq!(area_value_words(1.005, false), None);
        // Representable hundredths still word exactly.
        assert!(amount_value_words(0.29, false).unwrap().contains("(0.29 دج)"));
        assert!(amount_value_words(5888.64, false).is_some());
    }

    #[test]
    fn matn_tafqit_amount_genitive() {
        let nom = amount_value_words(2.0, false).unwrap();
        let genitive = amount_value_words(2.0, true).unwrap();
        assert_eq!(nom, "ديناران جزائريان (2 دج)");
        assert_eq!(genitive, "دينارين جزائريين (2 دج)");
    }

    #[test]
    fn matn_tafqit_area_count_year_date() {
        assert!(area_value_words(132.46, false).unwrap().contains("(132.46 م²)"));
        assert_eq!(count_value_words(125.0, false).as_deref(), Some("مائة وخمسة وعشرون (125)"));
        assert_eq!(count_value_words(1.5, false), None);
        assert_eq!(year_value_words(2026.0).as_deref(), Some("ألفان وستة وعشرون (2026)"));
        assert_eq!(date_value_words(20_260_304.0, false).as_deref(), Some("الرابع مارس عام ألفان وستة وعشرون (2026-03-04)"));
        assert_eq!(date_value_words(20_260_230.0, false), None, "30 February is not a date");
    }
}
