//! Arabic number/date → words (tafqit, `تفقيط`), ported from the reference Matn
//! implementation (`contract-engine/core/ce/letters.py` in younestech31/Matn) as a
//! specification, with its golden tests (`contract-engine/tests/test_letters.py`)
//! carried over as Rust unit tests below.
//!
//! The reference wording is flagged "inferred" there (the exact wording of the
//! legacy system is not documented); the tests pin the current wording, and
//! changing it is a deliberate, versioned decision.
//!
//! Amounts are handled as integer hundredths (cents) so no floating point is
//! involved: `5888.64` is `588_864`.
//!
//! The wording itself lives in `wordcraft_layout::tafqit` — the field evaluator's
//! linguistic core, reached from the `\* MatnAmount` format switches — and this
//! module delegates to it, so a value set through `matn.setAmount` and the same
//! field later re-evaluated by `references.updateFields` always agree. What stays
//! here is the parsing/normalization of user input and the golden tests.

/// The largest supported number (999 trillion), as in the reference.
pub use wordcraft_layout::tafqit::MAX_NUMBER;

/// The default legal currency of an Algerian notarial act.
pub const DEFAULT_CURRENCY: &str = wordcraft_layout::tafqit::DEFAULT_CURRENCY;

const INVALID_NUMBER: &str = "ليست قيمة رقمية صالحة";
const BAD_SEPARATORS: &str = "فواصل الرقم غير صالحة";
const BAD_CASE: &str = "حالة الإعراب غير مدعومة";
const BAD_DATE: &str = "تاريخ غير صالح — استعمل YYYY-MM-DD أو DD/MM/YYYY";

/// Grammatical case for the i'rab-sensitive forms (`nom` nominative, `gen` genitive).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Case {
    Nom,
    Gen,
}

impl Case {
    pub fn parse(s: &str) -> Result<Case, String> {
        match s {
            "nom" => Ok(Case::Nom),
            "gen" => Ok(Case::Gen),
            _ => Err(BAD_CASE.to_string()),
        }
    }

    pub fn is_gen(self) -> bool {
        self == Case::Gen
    }
}

fn normalize_digit_char(c: char) -> char {
    // Arabic-Indic (٠١٢٣…) and Extended Arabic-Indic/Persian (۰۱۲۳…) digits → Western.
    if ('\u{0660}'..='\u{0669}').contains(&c) {
        char::from_digit(c as u32 - 0x0660, 10).unwrap_or(c)
    } else if ('\u{06f0}'..='\u{06f9}').contains(&c) {
        char::from_digit(c as u32 - 0x06f0, 10).unwrap_or(c)
    } else {
        c
    }
}

/// Arabic-Indic / Persian digits → Western digits (for numeric parsing).
pub fn normalize_digits(text: &str) -> String {
    text.chars().map(normalize_digit_char).collect()
}

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// Read localized numeric input using the reference separator conventions: `1,5` is a
/// decimal comma, `2,000` thousands, `2.000.000,50` European grouping, `2,000,000.50`
/// Anglo grouping; Arabic-Indic digits and the Arabic separators `٬`/`٫` are accepted.
/// Returns `(negative, integer digits, fraction digits)`.
fn parse_decimal_parts(raw: &str) -> Result<(bool, String, String), String> {
    let cleaned: String = normalize_digits(raw).chars().filter(|c| !c.is_whitespace()).collect();
    let cleaned = cleaned.replace('\u{066c}', ",").replace('\u{066b}', ".");
    let (negative, body) = match cleaned.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, cleaned.strip_prefix('+').unwrap_or(&cleaned)),
    };
    let starts_digit = body.chars().next().is_some_and(|c| c.is_ascii_digit());
    let charset_ok = body.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',');
    if !starts_digit || !charset_ok {
        return Err(INVALID_NUMBER.to_string());
    }
    let has_comma = body.contains(',');
    let has_dot = body.contains('.');
    if has_comma && has_dot {
        let dec = if body.rfind(',').unwrap_or(0) > body.rfind('.').unwrap_or(0) { ',' } else { '.' };
        let group = if dec == ',' { '.' } else { ',' };
        let pos = body.rfind(dec).unwrap_or(0);
        let (integer, fraction) = (&body[..pos], &body[pos + 1..]);
        let groups: Vec<&str> = integer.split(group).collect();
        let valid = !integer.contains(dec)
            && all_digits(fraction)
            && (1..=3).contains(&groups[0].len())
            && all_digits(groups[0])
            && groups[1..].iter().all(|g| g.len() == 3 && all_digits(g));
        if !valid {
            return Err(BAD_SEPARATORS.to_string());
        }
        return Ok((negative, groups.concat(), fraction.to_string()));
    }
    if has_comma {
        let parts: Vec<&str> = body.split(',').collect();
        if parts.len() == 2 && all_digits(parts[0]) && all_digits(parts[1]) && parts[1].len() <= 2 {
            return Ok((negative, parts[0].to_string(), parts[1].to_string()));
        }
        if all_digits(parts[0]) && parts[0].len() <= 3 && parts[1..].iter().all(|g| g.len() == 3 && all_digits(g)) {
            return Ok((negative, parts.concat(), String::new()));
        }
        return Err(BAD_SEPARATORS.to_string());
    }
    if body.matches('.').count() > 1 {
        let parts: Vec<&str> = body.split('.').collect();
        if !(all_digits(parts[0]) && parts[0].len() <= 3 && parts[1..].iter().all(|g| g.len() == 3 && all_digits(g))) {
            return Err(BAD_SEPARATORS.to_string());
        }
        return Ok((negative, parts.concat(), String::new()));
    }
    match body.split_once('.') {
        Some((integer, fraction)) => Ok((negative, integer.to_string(), fraction.to_string())),
        None => Ok((negative, body.to_string(), String::new())),
    }
}

/// Parse an amount to integer hundredths, rejecting negatives, values over the supported
/// maximum, and fractions with a non-zero digit beyond the second decimal place — the
/// reference `parse_amount`, which expresses the amount as a Decimal quantized to 0.01.
pub fn parse_amount_cents(value: &str) -> Result<i64, String> {
    let (negative, integer, fraction) = parse_decimal_parts(value)?;
    if negative && (integer.bytes().any(|b| b != b'0') || fraction.bytes().any(|b| b != b'0')) {
        return Err("المبلغ لا يكون سالبًا".to_string());
    }
    let trimmed = integer.trim_start_matches('0');
    let int_digits = if trimmed.is_empty() { "0" } else { trimmed };
    if int_digits.len() > 15 {
        return Err("المبلغ يتجاوز الحد المدعوم للتفقيط".to_string());
    }
    let int_value: i64 = int_digits.parse().map_err(|_| INVALID_NUMBER.to_string())?;
    if int_value > MAX_NUMBER {
        return Err("المبلغ يتجاوز الحد المدعوم للتفقيط".to_string());
    }
    if fraction.len() > 2 && fraction[2..].bytes().any(|b| b != b'0') {
        return Err("المبلغ يتجاوز خانتين عشريتين".to_string());
    }
    let mut frac2 = fraction.clone();
    while frac2.len() < 2 {
        frac2.push('0');
    }
    let frac_value: i64 = frac2[..2].parse().map_err(|_| INVALID_NUMBER.to_string())?;
    Ok(int_value * 100 + frac_value)
}

/// [`parse_amount_cents`] for areas: the rejection messages name the area, as the
/// reference does by substitution.
pub fn parse_amount_cents_area(value: &str) -> Result<i64, String> {
    parse_amount_cents(value).map_err(|e| e.replace("المبلغ", "المساحة"))
}

/// The canonical stored form of an amount: two decimals, no grouping (`5888.64`).
pub fn canonical_amount(cents: i64) -> String {
    format!("{}.{:02}", cents / 100, cents.rem_euclid(100))
}

/// Cardinal number to words, through 999 trillion, with the digits in parentheses
/// when asked — delegated to [`wordcraft_layout::tafqit::number_words`].
pub fn number_to_words(n: i64, case: Case, with_numbers: bool) -> Result<String, String> {
    wordcraft_layout::tafqit::number_words(n, case.is_gen(), with_numbers)
}

/// An amount in hundredths to words (plus digits when asked), in `currency`:
/// delegated to [`wordcraft_layout::tafqit::amount_words_cents`].
pub fn amount_words_cents(cents: i64, currency: &str, case: Case, with_numbers: bool) -> String {
    wordcraft_layout::tafqit::amount_words_cents(cents, currency, case.is_gen(), with_numbers)
}

/// An area in hundredths to words (plus digits when asked): delegated to
/// [`wordcraft_layout::tafqit::area_words_cents`].
pub fn area_words_cents(cents: i64, case: Case, with_numbers: bool) -> String {
    wordcraft_layout::tafqit::area_words_cents(cents, case.is_gen(), with_numbers)
}

/// A date in words (ordinal day, month, year), with the ISO date in parentheses
/// when asked: delegated to [`wordcraft_layout::tafqit::date_words`].
pub fn date_to_words(d: &Ymd, case: Case, with_numbers: bool) -> String {
    wordcraft_layout::tafqit::date_words(d.year, d.month, d.day, case.is_gen(), with_numbers)
}

/// A date's year in words: delegated to [`wordcraft_layout::tafqit::year_words`].
pub fn year_to_words(d: &Ymd, with_numbers: bool) -> String {
    wordcraft_layout::tafqit::year_words(i64::from(d.year), with_numbers)
}

/// `الرابع مارس`: the ordinal day and the Algerian month name: delegated to
/// [`wordcraft_layout::tafqit::day_month_words`].
pub fn day_month_to_words(d: &Ymd) -> String {
    wordcraft_layout::tafqit::day_month_words(d.month, d.day)
}

/// An amount to words: the reference `amount_to_words`.
pub fn amount_to_words(value: &str, currency: &str, case: Case, with_numbers: bool) -> Result<String, String> {
    Ok(amount_words_cents(parse_amount_cents(value)?, currency, case, with_numbers))
}

/// An area to words: the reference `area_to_words`.
pub fn area_to_words(value: &str, case: Case, with_numbers: bool) -> Result<String, String> {
    Ok(area_words_cents(parse_amount_cents_area(value)?, case, with_numbers))
}

/// A calendar date (year, month, day).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ymd {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        2 => {
            if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn parse_three(parts: &[&str], order: (usize, usize, usize)) -> Option<Ymd> {
    let nums: Option<Vec<i64>> = parts.iter().map(|p| if all_digits(p) { p.parse().ok() } else { None }).collect();
    let nums = nums?;
    let candidate = Ymd { year: nums[order.0] as i32, month: nums[order.1] as u32, day: nums[order.2] as u32 };
    let valid = (1..=9999).contains(&candidate.year)
        && (1..=12).contains(&candidate.month)
        && candidate.day >= 1
        && candidate.day <= days_in_month(candidate.year, candidate.month)
        && nums[order.0] <= 9999
        && nums[order.1] <= 12
        && nums[order.2] <= 31;
    if valid { Some(candidate) } else { None }
}

/// Parse `YYYY-MM-DD`, `DD/MM/YYYY` or `YYYY/MM/DD` (an ISO timestamp keeps its date
/// part), with Arabic-Indic digits accepted — the reference `_as_date`.
pub fn parse_date(raw: &str) -> Result<Ymd, String> {
    let normalized = normalize_digits(raw);
    let compact: String = normalized.chars().filter(|c| !c.is_whitespace()).collect();
    let chars: Vec<char> = compact.chars().collect();
    let text: String = if chars.len() > 10 && (chars[10] == 'T' || chars[10] == ' ') { chars[..10].iter().collect() } else { compact };
    if text.contains('-') {
        let parts: Vec<&str> = text.split('-').collect();
        if parts.len() == 3 {
            if let Some(d) = parse_three(&parts, (0, 1, 2)) {
                return Ok(d);
            }
        }
        return Err(BAD_DATE.to_string());
    }
    if text.contains('/') {
        let parts: Vec<&str> = text.split('/').collect();
        if parts.len() == 3 {
            if let Some(d) = parse_three(&parts, (2, 1, 0)) {
                return Ok(d);
            }
            if let Some(d) = parse_three(&parts, (0, 1, 2)) {
                return Ok(d);
            }
        }
    }
    Err(BAD_DATE.to_string())
}

/// `2026-03-04` in ISO form.
pub fn iso_date(d: &Ymd) -> String {
    format!("{:04}-{:02}-{:02}", d.year, d.month, d.day)
}

fn fem_ordinal_unit(unit: i64) -> &'static str {
    match unit {
        1 => "الأولى",
        2 => "الثانية",
        3 => "الثالثة",
        4 => "الرابعة",
        5 => "الخامسة",
        6 => "السادسة",
        7 => "السابعة",
        8 => "الثامنة",
        9 => "التاسعة",
        _ => "",
    }
}

fn fem_ordinal_unit_compound(unit: i64) -> &'static str {
    match unit {
        1 => "الحادية",
        2 => "الثانية",
        3 => "الثالثة",
        4 => "الرابعة",
        5 => "الخامسة",
        6 => "السادسة",
        7 => "السابعة",
        8 => "الثامنة",
        9 => "التاسعة",
        _ => "",
    }
}

fn fem_ordinal_tens(tens: i64) -> &'static str {
    match tens {
        20 => "العشرون",
        30 => "الثلاثون",
        40 => "الأربعون",
        50 => "الخمسون",
        60 => "الستون",
        70 => "السبعون",
        80 => "الثمانون",
        90 => "التسعون",
        _ => "",
    }
}

fn fem_ordinal_hundreds(hundreds: i64) -> &'static str {
    match hundreds {
        100 => "المائة",
        200 => "المائتان",
        300 => "الثلاثمائة",
        400 => "الأربعمائة",
        500 => "الخمسمائة",
        600 => "الستمائة",
        700 => "السبعمائة",
        800 => "الثمانمائة",
        900 => "التسعمائة",
        _ => "",
    }
}

/// A 1-based page number (up to 999) as a feminine ordinal with «ال»: `1 → الأولى`,
/// `101 → المائة والأولى` — the reference `page_ordinal_feminine`.
pub fn format_page_ordinal(number: i64) -> Result<String, String> {
    if number < 1 {
        return Err("رقم الصفحة يجب أن يكون 1 على الأقل".to_string());
    }
    if number > 999 {
        return Err("رقم الصفحة يتجاوز الحد المدعوم (999)".to_string());
    }
    let hundreds = (number / 100) * 100;
    let rest = number % 100;
    let mut parts: Vec<String> = Vec::new();
    if hundreds != 0 {
        parts.push(fem_ordinal_hundreds(hundreds).to_string());
    }
    if rest != 0 {
        if rest <= 9 {
            parts.push(fem_ordinal_unit(rest).to_string());
        } else if rest == 10 {
            parts.push("العاشرة".to_string());
        } else if rest <= 19 {
            parts.push(format!("{} عشرة", fem_ordinal_unit_compound(rest - 10)));
        } else {
            let unit = rest % 10;
            let tens = (rest / 10) * 10;
            if unit == 0 {
                parts.push(fem_ordinal_tens(tens).to_string());
            } else {
                parts.push(format!("{} و{}", fem_ordinal_unit_compound(unit), fem_ordinal_tens(tens)));
            }
        }
    }
    Ok(parts.join(" و"))
}

/// The mandatory Matn Arabic pagination wording: `الصفحة الأولى والأخيرة` for a single
/// page, `الصفحة <ordinal> ../..` before the last, `الصفحة <ordinal> والأخيرة` on it —
/// the reference `format_page_label`.
pub fn format_page_label(current_page: i64, total_pages: i64) -> Result<String, String> {
    if total_pages < 1 {
        return Err("إجمالي الصفحات يجب أن يكون عددًا صحيحًا موجبًا".to_string());
    }
    if current_page < 1 {
        return Err("رقم الصفحة الحالية يجب أن يكون عددًا صحيحًا موجبًا".to_string());
    }
    if current_page > total_pages {
        return Err("رقم الصفحة الحالية لا يتجاوز إجمالي الصفحات".to_string());
    }
    let ordinal = if current_page <= 999 { format_page_ordinal(current_page)? } else { current_page.to_string() };
    let suffix = if current_page == total_pages { "والأخيرة" } else { "../.." };
    Ok(format!("الصفحة {ordinal} {suffix}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nom() -> Case {
        Case::Nom
    }

    #[test]
    fn numbers() {
        assert_eq!(number_to_words(0, nom(), false).unwrap(), "صفر");
        assert_eq!(number_to_words(7, nom(), false).unwrap(), "سبعة");
        assert!(number_to_words(2026, nom(), false).unwrap().starts_with("ألفان"));
        assert!(number_to_words(2_000_000, nom(), false).unwrap().contains("مليون"));
        assert_eq!(number_to_words(125, nom(), true).unwrap(), "مائة وخمسة وعشرون (125)");
        assert_eq!(number_to_words(30, Case::Gen, false).unwrap(), "ثلاثين");
        assert_eq!(number_to_words(2212, Case::Gen, false).unwrap(), "ألفين ومائتين واثني عشر");
        assert!(number_to_words(1_000_000_000_000_000, nom(), false).is_err());
    }

    #[test]
    fn amount_with_digits() {
        assert_eq!(amount_to_words("2000000", DEFAULT_CURRENCY, nom(), true).unwrap(), "مليونان دينار جزائري (2,000,000 دج)");
        assert_eq!(
            amount_to_words("5888.64", DEFAULT_CURRENCY, nom(), true).unwrap(),
            "خمسة آلاف وثمانمائة وثمانية وثمانون دينار جزائري وأربعة وستون سنتيم (5,888.64 دج)"
        );
        assert_eq!(amount_to_words("1", "يورو", nom(), true).unwrap(), "واحد يورو (1 يورو)");
        assert_eq!(amount_to_words("2.02", DEFAULT_CURRENCY, Case::Gen, true).unwrap(), "دينارين جزائريين وسنتيمين (2.02 دج)");
    }

    #[test]
    fn exact_money_words() {
        let cases: &[(&str, &str)] = &[
            ("0", "صفر دينار جزائري"),
            ("1", "دينار جزائري واحد"),
            ("2", "ديناران جزائريان"),
            ("3", "ثلاثة دنانير جزائرية"),
            ("11", "أحد عشر دينار جزائري"),
            ("1000", "ألف دينار جزائري"),
            ("1000.01", "ألف دينار جزائري وسنتيم واحد"),
            ("1000.50", "ألف دينار جزائري وخمسون سنتيم"),
            ("1000.75", "ألف دينار جزائري وخمسة وسبعون سنتيم"),
            ("12500000.00", "اثنا عشر مليون وخمسمائة ألف دينار جزائري"),
            ("12500000.50", "اثنا عشر مليون وخمسمائة ألف دينار جزائري وخمسون سنتيم"),
            ("0.01", "سنتيم واحد"),
            ("0.50", "خمسون سنتيم"),
            ("1.01", "دينار جزائري واحد وسنتيم واحد"),
            ("1.50", "دينار جزائري واحد وخمسون سنتيم"),
            ("1000000000", "مليار دينار جزائري"),
            (
                "999999999999999.99",
                "تسعمائة وتسعة وتسعون تريليون وتسعمائة وتسعة وتسعون مليار وتسعمائة وتسعة وتسعون مليون وتسعمائة وتسعة وتسعون ألف وتسعمائة وتسعة وتسعون دينار جزائري وتسعة وتسعون سنتيم",
            ),
        ];
        for (value, expected) in cases {
            assert_eq!(amount_to_words(value, DEFAULT_CURRENCY, nom(), false).unwrap(), *expected, "value {value}");
        }
    }

    #[test]
    fn money_normalization() {
        let cases: &[(&str, i64)] = &[
            ("1,5", 150),
            ("2,000", 200_000),
            ("2.000.000,50", 200_000_050),
            ("2,000,000.50", 200_000_050),
            ("٢٬٠٠٠٬٠٠٠٫٥٠", 200_000_050),
            ("۲٬۰۰۰٬۰۰۰٫۵۰", 200_000_050),
            ("2\u{a0}000\u{202f}000,50", 200_000_050),
            ("1.5000", 150),
        ];
        for (value, expected_cents) in cases {
            assert_eq!(parse_amount_cents(value).unwrap(), *expected_cents, "value {value}");
        }
    }

    #[test]
    fn money_errors() {
        for invalid in ["abc", "-1", "0.001", "1.2345", "1000000000000000", "1,2,3"] {
            assert!(amount_to_words(invalid, DEFAULT_CURRENCY, nom(), false).is_err(), "value {invalid}");
            assert!(area_to_words(invalid, nom(), false).is_err(), "area {invalid}");
        }
        assert!(Case::parse("invalid").is_err());
    }

    #[test]
    fn date_parts() {
        let d = parse_date("2026-03-04").unwrap();
        assert!(year_to_words(&d, false).starts_with("ألفان"));
        assert_eq!(day_month_to_words(&d), "الرابع مارس");
        assert_eq!(date_to_words(&d, nom(), false), "الرابع مارس عام ألفان وستة وعشرون");
        assert_eq!(date_to_words(&d, nom(), true), "الرابع مارس عام ألفان وستة وعشرون (2026-03-04)");
        assert_eq!(year_to_words(&d, true), "ألفان وستة وعشرون (2026)");
        assert_eq!(iso_date(&parse_date("04/03/2026").unwrap()), "2026-03-04");
        assert_eq!(iso_date(&parse_date("٢٠٢٦/٠٣/٠٤").unwrap()), "2026-03-04");
        assert_eq!(date_to_words(&parse_date("1998-12-12").unwrap(), nom(), false), "الثاني عشر ديسمبر عام ألف وتسعمائة وثمانية وتسعون");
        assert_eq!(date_to_words(&parse_date("2026-12-22").unwrap(), Case::Gen, false), "الثاني والعشرين ديسمبر عام ألفين وستة وعشرين");
        assert!(parse_date("2026-13-01").is_err());
        assert!(parse_date("abc").is_err());
        assert!(parse_date("2026-02-30").is_err());
        assert_eq!(date_to_words(&parse_date("2026-01-30").unwrap(), Case::Gen, false), "الثلاثين جانفي عام ألفين وستة وعشرين");
    }

    #[test]
    fn area_goldens() {
        assert_eq!(area_to_words("132.46", Case::Gen, false).unwrap(), "مائة واثنين وثلاثين متر مربع وستة وأربعين ديسيمتر مربع");
        assert_eq!(area_to_words("132.46", nom(), false).unwrap(), "مائة واثنان وثلاثون متر مربع وستة وأربعون ديسيمتر مربع");
        assert_eq!(area_to_words("0.01", nom(), false).unwrap(), "ديسيمتر مربع واحد");
        assert_eq!(area_to_words("0.02", Case::Gen, false).unwrap(), "ديسيمترين مربعين");
        assert_eq!(area_to_words("2", Case::Gen, false).unwrap(), "مترين مربعين");
        assert_eq!(area_to_words("3", nom(), false).unwrap(), "ثلاثة أمتار مربعة");
        assert_eq!(area_to_words("٠٫٥٠", nom(), false).unwrap(), "خمسون ديسيمتر مربع");
        assert_eq!(area_to_words("132.46", nom(), true).unwrap(), "مائة واثنان وثلاثون متر مربع وستة وأربعون ديسيمتر مربع (132.46 م²)");
        assert_eq!(area_to_words("2", Case::Gen, true).unwrap(), "مترين مربعين (2 م²)");
    }

    #[test]
    fn page_ordinals() {
        let cases: &[(i64, &str)] = &[
            (1, "الأولى"),
            (2, "الثانية"),
            (10, "العاشرة"),
            (11, "الحادية عشرة"),
            (12, "الثانية عشرة"),
            (20, "العشرون"),
            (21, "الحادية والعشرون"),
            (30, "الثلاثون"),
            (100, "المائة"),
            (101, "المائة والأولى"),
            (111, "المائة والحادية عشرة"),
            (200, "المائتان"),
            (999, "التسعمائة والتاسعة والتسعون"),
        ];
        for (n, expected) in cases {
            assert_eq!(format_page_ordinal(*n).unwrap(), *expected, "n {n}");
        }
        assert!(format_page_ordinal(0).is_err());
        assert!(format_page_ordinal(1000).is_err());
        assert_eq!(format_page_label(1, 1).unwrap(), "الصفحة الأولى والأخيرة");
        assert_eq!(format_page_label(2, 5).unwrap(), "الصفحة الثانية ../..");
        assert_eq!(format_page_label(5, 5).unwrap(), "الصفحة الخامسة والأخيرة");
        assert!(format_page_label(6, 5).is_err());
        assert!(format_page_label(0, 5).is_err());
    }
}
