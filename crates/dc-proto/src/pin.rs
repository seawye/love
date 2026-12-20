//! Values of the pinned build. Moving the pin changes these together.
//! Sources: `design/snapshot/BUILD`, `WEB_BUILD.json`, `TRAFFIC/identify.json`.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{OnceLock, RwLock};

/// The web build the live client of the same desktop version reports (`client_build_number` of
/// `TRAFFIC/login-page-logged-out.json`); the rest of the pin is the snapshot's (`design/snapshot/BUILD`).
pub const CLIENT_BUILD_NUMBER: u32 = 698700;
pub const CLIENT_VERSION: &str = "1.0.9267";
pub const RELEASE_CHANNEL: &str = "stable";
/// `VERSION_HASH` in `WEB_BUILD.json`.
pub const VERSION_HASH: &str = "ddd3ac868c0b62c053a5f99f95007f819560e30e";
pub const ELECTRON_VERSION: &str = "44.10.0";
pub const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) discord/1.0.9267 Chrome/152.0.7977.169 Electron/44.10.0 Safari/537.36";
pub const SEC_CH_UA: &str = "\"Not?A_Brand\";v=\"24\", \"Chromium\";v=\"152\"";

static LIVE_BUILD_NUMBER: AtomicU32 = AtomicU32::new(CLIENT_BUILD_NUMBER);

fn live_client_version_slot() -> &'static RwLock<Option<String>> {
    static SLOT: OnceLock<RwLock<Option<String>>> = OnceLock::new();
    SLOT.get_or_init(|| RwLock::new(None))
}

/// Active Discord web build number (auto-refreshed at startup, falling back to `CLIENT_BUILD_NUMBER`).
pub fn client_build_number() -> u32 {
    LIVE_BUILD_NUMBER.load(Ordering::Relaxed)
}

/// Active Discord desktop client version (auto-refreshed at startup, falling back to `CLIENT_VERSION`).
pub fn client_version() -> String {
    live_client_version_slot()
        .read()
        .ok()
        .and_then(|v| v.clone())
        .unwrap_or_else(|| CLIENT_VERSION.to_owned())
}

/// Active User-Agent with the latest detected `client_version`.
pub fn user_agent() -> String {
    let ver = client_version();
    if ver == CLIENT_VERSION {
        USER_AGENT.to_owned()
    } else {
        USER_AGENT.replace(
            &format!("discord/{CLIENT_VERSION}"),
            &format!("discord/{ver}"),
        )
    }
}

/// Updates the runtime Discord protocol version overrides after validating plausibility.
pub fn update_live_version(build_number: Option<u32>, version: Option<String>) {
    if let Some(num) = build_number
        && num >= CLIENT_BUILD_NUMBER
        && num < 9_999_999
    {
        LIVE_BUILD_NUMBER.store(num, Ordering::Relaxed);
    }
    if let Some(ver) = version {
        let trimmed = ver.trim();
        if trimmed.starts_with("1.0.")
            && trimmed.len() <= 16
            && trimmed.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            && let Ok(mut slot) = live_client_version_slot().write()
        {
            *slot = Some(trimmed.to_owned());
        }
    }
}

pub const API_VERSION: u32 = 9;
pub const WEBAPP_ORIGIN: &str = "https://discordapp.com";
pub const API_BASE: &str = "https://discordapp.com/api/v9";
pub const CDN_HOST: &str = "cdn.discordapp.com";
pub const GATEWAY_ENDPOINT: &str = "wss://gateway.discord.gg";

/// Module 868, `capabilities`: 1734653, or this value with channel obfuscation on, as the pinned session sent.
pub const GATEWAY_CAPABILITIES: u64 = 1767421;
/// Module 903063, `client_heartbeat_version`.
pub const QOS_HEARTBEAT_VERSION: u64 = 31;

/// Discord's epoch, the zero of every snowflake.
pub const SNOWFLAKE_EPOCH_MS: u64 = 1_420_070_400_000;

/// A message nonce: a snowflake for the current moment, as the client generates them.
pub fn nonce_at(unix_ms: u64) -> String {
    ((unix_ms - SNOWFLAKE_EPOCH_MS) << 22).to_string()
}

#[cfg(test)]
mod tests {
    use super::nonce_at;

    #[test]
    fn nonce_is_a_snowflake_for_that_moment() {
        // Recorded send: nonce 1568723187389169664 decodes to this millisecond.
        let recorded: u64 = 1568723187389169664;
        let unix_ms = (recorded >> 22) + super::SNOWFLAKE_EPOCH_MS;
        assert_eq!(nonce_at(unix_ms), (recorded >> 22 << 22).to_string());
    }
}
