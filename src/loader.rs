/// Loader — fetches and merges all configured sanctions lists.
///
/// Each list is optional. If a path env var is not set or the file
/// doesn't exist, that list is silently skipped with a warning.
///
/// Environment variables:
///   SDN_PATH   — OFAC SDN XML   (default: /root/sanctions/SDN.XML)
///   UN_PATH    — UN Consolidated XML
///   EU_PATH    — EU Financial Sanctions XML
///   UK_PATH   — HMT UK Sanctions CSV
///
/// Download helper scripts are in scripts/update_lists.sh

use eyre::Result;
use tracing::{info, warn};
use crate::parser::SdnEntry;

pub struct ListStats {
    pub total:  usize,
    pub ofac:   usize,
    pub un:     usize,
    pub eu:     usize,
    pub uk:    usize,
}

pub fn load_all() -> Result<(Vec<SdnEntry>, ListStats)> {
    let mut all: Vec<SdnEntry> = Vec::with_capacity(50_000);

    // OFAC — always required
    let sdn_path = std::env::var("SDN_PATH")
        .unwrap_or_else(|_| "/root/sanctions/SDN.XML".to_string());
    let ofac = crate::parser::parse_sdn(&sdn_path)?;
    let ofac_count = ofac.len();
    info!("OFAC: {} entries from {}", ofac_count, sdn_path);
    all.extend(ofac);

    // UN — optional
    let un_count = load_optional(
        "UN_PATH",
        "UN consolidated list",
        |path| crate::un_parser::parse_un(path),
        &mut all,
    );

    // EU — optional
    let eu_count = load_optional(
        "EU_PATH",
        "EU financial sanctions",
        |path| crate::eu_parser::parse_eu(path),
        &mut all,
    );

    // HMT — optional
    let uk_count = load_optional(
        "UK_PATH",
        "UK sanctions list",
        |path| crate::uk_parser::parse_uk(path),
        &mut all,
    );

    let total = all.len();
    info!(
        "Total entries loaded: {} (OFAC={} UN={} EU={} UK={})",
        total, ofac_count, un_count, eu_count, uk_count
    );

    Ok((all, ListStats {
        total,
        ofac: ofac_count,
        un:   un_count,
        eu:   eu_count,
        uk:  uk_count,
    }))
}

fn load_optional<F>(
    env_var: &str,
    label:   &str,
    parse:   F,
    all:     &mut Vec<SdnEntry>,
) -> usize
where
    F: Fn(&str) -> Result<Vec<SdnEntry>>,
{
    let path = match std::env::var(env_var) {
        Ok(p) => p,
        Err(_) => {
            info!("{}: not configured (set {} to enable)", label, env_var);
            return 0;
        }
    };

    if !std::path::Path::new(&path).exists() {
        warn!("{}: file not found at {} — skipping", label, path);
        return 0;
    }

    match parse(&path) {
        Ok(entries) => {
            let count = entries.len();
            info!("{}: {} entries from {}", label, count, path);
            all.extend(entries);
            count
        }
        Err(e) => {
            warn!("{}: parse failed — {} — skipping", label, e);
            0
        }
    }
}
