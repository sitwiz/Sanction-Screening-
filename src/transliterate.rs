/// Transliteration variant expansion for sanctions screening.
///
/// Architecture: token-level expansion only.
///
/// We expand each TOKEN into its known variants, then use those variant
/// tokens to query retrieval buckets. Scoring always runs on the original
/// input string — no distortion, no combinatorial explosion.
///
/// Example:
///   Input: "MUHAMMAD BIN LADEN"
///   Token variants:
///     MUHAMMAD → [MOHAMMED, MOHAMMAD, MOHAMED, ...]
///     BIN      → [IBN, BEN, ABN]
///     LADEN    → [LADIN, LADEEN]
///
///   We query the index using all variant tokens individually.
///   Score is computed against the original "MUHAMMAD BIN LADEN".

static VARIANT_GROUPS: &[&[&str]] = &[
    // ── Arabic given names ─────────────────────────────────────────
    &["MUHAMMAD", "MOHAMMED", "MOHAMMAD", "MOHAMED", "MUHAMMED",
      "MOHAMAD", "MUHAMAD", "MAHAMMAD", "MEHMED", "MEHMET"],
    &["OSAMA", "USAMA", "OUSSAMA", "OUSAMA"],
    &["HASSAN", "HASAN", "HUSSAN"],
    &["HUSSAIN", "HUSAYN", "HOSSEIN", "HUSSEIN", "HUSEIN", "HUSSIEN"],
    &["ALI", "ALEE", "ALIE"],
    &["OMAR", "UMAR", "OMER"],
    &["IBRAHIM", "EBRAHIM", "ABRAHAM", "EBRAHEEM", "IBRAHEEM"],
    &["ISMAIL", "ESMAIL", "ISMAEEL", "ISMAEL", "ISMAIEL"],
    &["KHALID", "KHALED", "KHALEED", "CHALID"],
    &["SALEH", "SALIH", "SALAH"],
    &["ABDALLAH", "ABDULLAH", "ABDULLA"],
    &["ABDULRAHMAN", "ABDURRAHMAN", "ABDELRAHMAN", "ABDERRAHMAN", "ABDURAHMAN"],
    &["AHMAD", "AHMED", "AHAMED"],
    &["MUSTAFA", "MOSTAFA", "MOUSTAFA", "MUSTAPHA"],
    &["YUSUF", "YOUSEF", "YOUSSEF", "YOUSUF", "YOSEF", "YUSEF", "YUSOF"],
    &["MANSOUR", "MANSUR", "MANSOOR"],
    &["NASSER", "NASIR", "NASER", "NASSIR", "NASR"],
    &["TARIQ", "TAREK", "TARIQUE"],
    &["WALID", "WALED", "WALEED"],
    &["KARIM", "KAREEM"],
    &["RASHID", "RASHED", "RASHEED"],
    &["JAMAL", "DJAMAL", "GAMAL"],
    &["FAISAL", "FAYSAL", "FEISAL"],
    &["ZIAD", "ZIYAD"],
    &["BILAL", "BELAL", "BILEL"],
    &["SAED", "SAID", "SAEED", "SAYED"],
    &["HAMID", "HAMED", "HAMEED"],
    &["ADEL", "ADIL", "ADEEL"],
    &["FOUAD", "FUAD"],
    &["NABIL", "NABEEL"],
    &["TALIB", "TALEB"],
    &["RAHIM", "RAHEEM"],
    &["SULEIMAN", "SULAYMAN", "SULEYMAN", "SULAIMAN", "SOULEIMANE"],
    &["ISSA", "ISA", "EISA", "ESSA"],
    &["YAHYA", "YAHIA", "YEHIA"],
    &["MUSA", "MOUSSA", "MOUSA"],
    &["DAWUD", "DAOUD", "DAUD"],
    &["IDRIS", "EDRISS", "EDRIS", "IDRISS"],
    &["QASSEM", "QASIM", "KASSEM", "KASIM"],
    &["ANWAR", "ANOUAR"],
    &["AZIZ", "AZEEZ"],
    &["BASHIR", "BESHIR", "BACHIR"],
    &["HABIB", "HABEEB"],
    &["HAMZA", "HAMZAH", "HAMZEH"],
    &["KAMAL", "KEMAL", "KAMIL", "KAMEEL"],
    &["MAHDI", "MEHDI"],
    &["MAJID", "MAJED", "MAGED"],
    &["MALIK", "MALEK", "MALICK"],
    &["MUNIR", "MONIR", "MOUNIR"],
    &["NAIM", "NAEEM"],
    &["RAFIQ", "RAFIK"],
    &["RAMZI", "RAMZY"],
    &["RIDA", "REDA", "RIDHA", "REZA"],
    &["SAAD", "SAD"],
    &["TAHA", "TAHHA"],
    &["YAHYA", "YAHIA"],
    &["ZAKARIYA", "ZAKARIA", "ZAKARIYYA"],

    // ── Arabic surnames ───────────────────────────────────────────
    &["LADEN", "LADIN", "LADEEN"],
    &["ZAWAHIRI", "ZAWAHRI"],
    &["ZARQAWI", "ZARKAWI"],
    &["MASRI", "MASRY", "MISRI"],

    // ── Arabic patronymics ─────────────────────────────────────────
    &["BIN", "IBN", "BEN", "ABN"],

    // ── Cyrillic / Slavic ─────────────────────────────────────────
    &["VLADIMIR", "WLADIMIR", "VLADIMYR", "WOLODYMYR"],
    &["ALEKSEI", "ALEKSEY", "ALEXEI", "ALEXEY"],
    &["MIKHAIL", "MICHAIL", "MIKAEL"],
    &["NIKOLAI", "NIKOLAY", "NICOLAI"],
    &["SERGEI", "SERGEY"],
    &["ANDREI", "ANDREY", "ANDRIY"],
    &["VIKTOR", "VICTOR"],
    &["DMITRI", "DMITRY", "DIMITRI"],
    &["YURI", "YURY", "JURIY"],
    &["EVGENI", "EVGENY", "YEVGENI", "YEVGENY"],
    &["ANATOLI", "ANATOLY"],
    &["BORIS", "BORYS"],
    &["PYOTR", "PIOTR", "PETR"],
    &["VASILI", "VASILY", "WASSILY"],
    &["MAXIM", "MAKSIM", "MAKSYM"],
    &["OLEG", "OLEH"],
    &["TIMUR", "TEYMUR", "TYMUR"],

    // ── Korean ────────────────────────────────────────────────────
    &["JONG", "JUNG", "CHONG"],
    &["CHOL", "CHUL", "CHEOL"],
];

/// Build a lookup map: uppercase token → list of variant tokens.
/// Called once at startup inside SdnIndex::build().
pub fn build_variant_map() -> std::collections::HashMap<String, Vec<String>> {
    let mut map: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::with_capacity(512);

    for group in VARIANT_GROUPS {
        let variants: Vec<String> = group.iter().map(|s| s.to_string()).collect();
        for variant in group.iter() {
            let others: Vec<String> = variants.iter()
                .filter(|v| v.as_str() != *variant)
                .cloned()
                .collect();
            map.entry(variant.to_string())
                .or_default()
                .extend(others);
        }
    }

    for variants in map.values_mut() {
        variants.sort_unstable();
        variants.dedup();
    }

    map
}

/// Expand a single normalised, uppercased token into all its known variants.
/// Returns the original token plus all variants.
/// Original is always first so retrieval prioritises it.
pub fn expand_token<'a>(
    token: &str,
    variant_map: &'a std::collections::HashMap<String, Vec<String>>,
) -> Vec<String> {
    let mut result = vec![token.to_string()];
    if let Some(variants) = variant_map.get(token) {
        result.extend(variants.iter().cloned());
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_muhammad_variants() {
        let map = build_variant_map();
        let variants = expand_token("MUHAMMAD", &map);
        assert!(variants.contains(&"MOHAMMED".to_string()));
        assert!(variants.contains(&"MOHAMMAD".to_string()));
        assert!(variants.contains(&"MOHAMED".to_string()));
        assert_eq!(variants[0], "MUHAMMAD"); // original first
    }

    #[test]
    fn test_bin_variants() {
        let map = build_variant_map();
        let variants = expand_token("BIN", &map);
        assert!(variants.contains(&"IBN".to_string()));
        assert!(variants.contains(&"BEN".to_string()));
    }

    #[test]
    fn test_laden_variants() {
        let map = build_variant_map();
        let variants = expand_token("LADEN", &map);
        assert!(variants.contains(&"LADIN".to_string()));
    }

    #[test]
    fn test_no_variant() {
        let map = build_variant_map();
        let variants = expand_token("SMITH", &map);
        assert_eq!(variants, vec!["SMITH"]);
    }
}
