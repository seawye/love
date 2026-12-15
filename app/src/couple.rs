//! Couple Mode ("Для двоих") settings and helpers: pinned partner DM shortcut,
//! "days together" counter, and custom Russian splash quotes.

use crate::storage;
use chrono::{Local, NaiveDate};

const KEY_PARTNER: &str = "love.partner_id";
const KEY_SINCE: &str = "love.together_since";
const KEY_QUOTES: &str = "love.splash_quotes";

const DEFAULT_QUOTES: &[&str] = &[
    "Love загружается — уже скоро на связи ♥",
    "Считаем секунды до следующего сообщения...",
    "Подключаем приватный канал для двоих ♥",
    "Настраиваем чистый звук и 60 FPS...",
    "Всё своё, без лишнего шума и рекламы.",
];

pub fn partner_raw() -> String {
    storage::get(KEY_PARTNER)
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

pub fn set_partner(text: &str) {
    let trimmed = text.trim();
    storage::set(KEY_PARTNER, serde_json::json!(trimmed));
}

pub fn partner_id() -> Option<u64> {
    let raw = partner_raw();
    let trimmed = raw.trim();
    if trimmed.len() >= 15 && trimmed.bytes().all(|b| b.is_ascii_digit()) {
        trimmed.parse().ok()
    } else {
        None
    }
}

/// Matches a DM channel or recipient against the configured partner query:
/// supports numeric User ID, numeric DM Channel ID, `@username`, username, or display name.
pub fn matches_partner(
    channel_id: u64,
    user_id: u64,
    username: &str,
    global_name: Option<&str>,
) -> bool {
    let raw = partner_raw();
    let query = raw.trim().trim_start_matches('@');
    if query.is_empty() {
        return false;
    }
    if let Ok(id) = query.parse::<u64>() {
        return id == user_id || id == channel_id;
    }
    if username.eq_ignore_ascii_case(query) {
        return true;
    }
    if let Some(display) = global_name
        && display.eq_ignore_ascii_case(query)
    {
        return true;
    }
    false
}

pub fn together_since_raw() -> String {
    storage::get(KEY_SINCE)
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

pub fn set_together_since(text: &str) {
    storage::set(KEY_SINCE, serde_json::json!(text.trim()));
}

pub fn parse_date(raw: &str) -> Option<NaiveDate> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    NaiveDate::parse_from_str(s, "%d.%m.%Y")
        .or_else(|_| NaiveDate::parse_from_str(s, "%Y-%m-%d"))
        .or_else(|_| NaiveDate::parse_from_str(s, "%d/%m/%Y"))
        .ok()
}

pub fn together_days() -> Option<i64> {
    let start = parse_date(&together_since_raw())?;
    let today = Local::now().date_naive();
    let days = (today - start).num_days() + 1;
    (days >= 1).then_some(days)
}

fn days_word(n: i64) -> &'static str {
    let abs = n.abs();
    let mod100 = abs % 100;
    let mod10 = abs % 10;
    if (11..=14).contains(&mod100) {
        "дней"
    } else if mod10 == 1 {
        "день"
    } else if (2..=4).contains(&mod10) {
        "дня"
    } else {
        "дней"
    }
}

pub fn together_label() -> Option<String> {
    let days = together_days()?;
    Some(format!("Вместе {days} {}", days_word(days)))
}

pub fn splash_quotes_raw() -> String {
    storage::get(KEY_QUOTES)
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

pub fn set_splash_quotes(text: &str) {
    storage::set(KEY_QUOTES, serde_json::json!(text));
}

pub fn pick_splash_quote(seed: usize) -> String {
    let raw = splash_quotes_raw();
    let custom: Vec<&str> = raw
        .split(['\n', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if !custom.is_empty() {
        return custom[seed % custom.len()].to_owned();
    }
    DEFAULT_QUOTES[seed % DEFAULT_QUOTES.len()].to_owned()
}
