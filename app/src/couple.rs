//! Couple Mode ("Для двоих") settings and helpers: pinned partner DM shortcut
//! and "days together" counter.

use crate::storage;
use chrono::{Local, NaiveDate};

const KEY_PARTNER: &str = "love.partner_id";
const KEY_SINCE: &str = "love.together_since";

pub fn partner_raw() -> String {
    storage::get(KEY_PARTNER)
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

pub fn set_partner(text: &str) {
    let trimmed = text.trim();
    storage::set(KEY_PARTNER, serde_json::json!(trimmed));
}

/// Matches a DM channel or recipient against the configured partner query:
/// supports numeric User ID, numeric DM Channel ID, `@username`, username,
/// display name, or case-insensitive substring match (>= 2 chars).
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
    let query_lower = query.to_lowercase();
    let user_lower = username.to_lowercase();
    if user_lower == query_lower || (query_lower.chars().count() >= 2 && user_lower.contains(&query_lower)) {
        return true;
    }
    if let Some(display) = global_name {
        let display_lower = display.to_lowercase();
        if display_lower == query_lower
            || (query_lower.chars().count() >= 2 && display_lower.contains(&query_lower))
        {
            return true;
        }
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
