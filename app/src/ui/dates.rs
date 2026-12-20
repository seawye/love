//! Locale-aware date formatting (RU/EN) for UI surfaces that previously used English `chrono::format`.

use chrono::Datelike;

const RU_MONTHS_GENITIVE: [&str; 12] = [
    "января",
    "февраля",
    "марта",
    "апреля",
    "мая",
    "июня",
    "июля",
    "августа",
    "сентября",
    "октября",
    "ноября",
    "декабря",
];

const RU_MONTHS_NOMINATIVE: [&str; 12] = [
    "Январь",
    "Февраль",
    "Март",
    "Апрель",
    "Май",
    "Июнь",
    "Июль",
    "Август",
    "Сентябрь",
    "Октябрь",
    "Ноябрь",
    "Декабрь",
];

const RU_MONTHS_SHORT: [&str; 12] = [
    "янв.", "февр.", "мар.", "апр.", "мая", "июн.", "июл.", "авг.", "сент.", "окт.", "нояб.",
    "дек.",
];

const EN_MONTHS_LONG: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

const EN_MONTHS_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

#[inline]
pub(crate) fn is_russian() -> bool {
    dc_intl::locale().starts_with("ru")
}

/// Long date: `20 декабря 2026` (RU) or `December 20, 2026` (EN).
pub(crate) fn format_date_long<D: Datelike>(date: &D) -> String {
    format_date_long_in(date, is_russian())
}

/// Short date: `20 дек. 2026` (RU) or `Dec 20, 2026` (EN).
pub(crate) fn format_date_short<D: Datelike>(date: &D) -> String {
    format_date_short_in(date, is_russian())
}

/// Short month + year: `дек. 2026` (RU) or `Dec 2026` (EN).
pub(crate) fn format_month_year_short<D: Datelike>(date: &D) -> String {
    format_month_year_short_in(date, is_russian())
}

/// Full month + year: `Декабрь 2026` (RU) or `December 2026` (EN).
pub(crate) fn format_month_year_long<D: Datelike>(date: &D) -> String {
    format_month_year_long_in(date, is_russian())
}

fn month_index<D: Datelike>(date: &D) -> usize {
    (date.month0() as usize).min(11)
}

fn format_date_long_in<D: Datelike>(date: &D, ru: bool) -> String {
    let idx = month_index(date);
    if ru {
        format!("{} {} {}", date.day(), RU_MONTHS_GENITIVE[idx], date.year())
    } else {
        format!("{} {}, {}", EN_MONTHS_LONG[idx], date.day(), date.year())
    }
}

fn format_date_short_in<D: Datelike>(date: &D, ru: bool) -> String {
    let idx = month_index(date);
    if ru {
        format!("{} {} {}", date.day(), RU_MONTHS_SHORT[idx], date.year())
    } else {
        format!("{} {}, {}", EN_MONTHS_SHORT[idx], date.day(), date.year())
    }
}

fn format_month_year_short_in<D: Datelike>(date: &D, ru: bool) -> String {
    let idx = month_index(date);
    if ru {
        format!("{} {}", RU_MONTHS_SHORT[idx], date.year())
    } else {
        format!("{} {}", EN_MONTHS_SHORT[idx], date.year())
    }
}

fn format_month_year_long_in<D: Datelike>(date: &D, ru: bool) -> String {
    let idx = month_index(date);
    if ru {
        format!("{} {}", RU_MONTHS_NOMINATIVE[idx], date.year())
    } else {
        format!("{} {}", EN_MONTHS_LONG[idx], date.year())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    #[test]
    fn formats_russian_and_english_dates() {
        let d = NaiveDate::from_ymd_opt(2026, 12, 20).unwrap();
        assert_eq!(format_date_long_in(&d, true), "20 декабря 2026");
        assert_eq!(format_date_long_in(&d, false), "December 20, 2026");
        assert_eq!(format_date_short_in(&d, true), "20 дек. 2026");
        assert_eq!(format_date_short_in(&d, false), "Dec 20, 2026");
        assert_eq!(format_month_year_short_in(&d, true), "дек. 2026");
        assert_eq!(format_month_year_short_in(&d, false), "Dec 2026");
        assert_eq!(format_month_year_long_in(&d, true), "Декабрь 2026");
        assert_eq!(format_month_year_long_in(&d, false), "December 2026");
    }
}
