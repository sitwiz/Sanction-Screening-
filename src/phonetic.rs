/// Double Metaphone implementation tuned for sanctions screening
/// Handles Arabic, Slavic, Germanic, and Romance name patterns

#[derive(Debug, Clone, PartialEq)]
pub struct MetaphoneCode {
    pub primary:   String,
    pub alternate: String,
}

impl MetaphoneCode {
    fn new() -> Self {
        Self {
            primary:   String::with_capacity(8),
            alternate: String::with_capacity(8),
        }
    }

    fn add(&mut self, p: &str, a: &str) {
        self.primary.push_str(p);
        self.alternate.push_str(a);
    }

    fn add_both(&mut self, c: &str) {
        self.primary.push_str(c);
        self.alternate.push_str(c);
    }
}

/// Preprocess name for sanctions-specific patterns
fn preprocess(input: &str) -> String {
    let upper = input.to_uppercase();
    let mut result = String::with_capacity(upper.len());

    // Strip non-alpha except spaces (we handle spaces separately)
    for c in upper.chars() {
        if c.is_ascii_alphabetic() || c == ' ' {
            result.push(c);
        }
    }

    // Sanctions-specific prefix normalisation
    // Handle each word separately
    let words: Vec<&str> = result.split_whitespace().collect();
    let normalised: Vec<String> = words.iter().map(|w| {
        // Arabic articles — strip entirely
        match *w {
            "AL" | "EL" | "UL" | "AS" | "AT" | "AD" |
            "AN" | "AR" | "AZ" | "AS" => String::new(),
            // Arabic patronymics — normalise
            "BIN" | "IBN" | "ABN" => "BN".to_string(),
            "ABU" => "AB".to_string(),
            // ABDUL/ABDEL/ABDU — normalise to ABD
            w if w.starts_with("ABDEL") => format!("ABD{}", &w[5..]),
            w if w.starts_with("ABDUL") => format!("ABD{}", &w[5..]),
            w if w.starts_with("ABDU")  => format!("ABD{}", &w[4..]),
            _ => w.to_string(),
        }
    })
    .filter(|w| !w.is_empty())
    .collect();

    normalised.join("")
}

fn is_vowel(c: char) -> bool {
    matches!(c, 'A' | 'E' | 'I' | 'O' | 'U' | 'Y')
}

fn char_at(s: &[char], i: isize) -> char {
    if i < 0 || i >= s.len() as isize {
        '\0'
    } else {
        s[i as usize]
    }
}

fn slice_eq(s: &[char], start: isize, text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if char_at(s, start + i as isize) != c {
            return false;
        }
    }
    true
}

fn slice_eq_any(s: &[char], start: isize, options: &[&str]) -> bool {
    options.iter().any(|opt| slice_eq(s, start, opt))
}

/// Compute Double Metaphone code for a single preprocessed word
pub fn double_metaphone(input: &str) -> MetaphoneCode {
    let preprocessed = preprocess(input);
    if preprocessed.is_empty() {
        return MetaphoneCode::new();
    }

    let chars: Vec<char> = preprocessed.chars().collect();
    let len = chars.len() as isize;
    let mut code = MetaphoneCode::new();
    let mut i: isize = 0;

    // Handle special starting sequences
    if slice_eq_any(&chars, 0, &["AE", "GN", "KN", "PN", "WR"]) {
        i = 1;
    }

    // Initial vowel → A
    if is_vowel(chars[0]) {
        code.add_both("A");
        i = 1;
    }

    while i < len {
        if code.primary.len() >= 6 { break; }

        let c = char_at(&chars, i);

        match c {
            'A' | 'E' | 'I' | 'O' | 'U' | 'Y' => {
                // Vowels only encoded at start (handled above)
                i += 1;
            }

            'B' => {
                // Silent B after M at end
                if !(i == len - 1 && char_at(&chars, i - 1) == 'M') {
                    code.add_both("P");
                }
                i += if char_at(&chars, i + 1) == 'B' { 2 } else { 1 };
            }

            'C' => {
                // Various C rules
                if i > 1
                    && !is_vowel(char_at(&chars, i - 2))
                    && slice_eq(&chars, i - 1, "ACH")
                    && char_at(&chars, i + 2) != 'I'
                    && (char_at(&chars, i + 2) != 'E'
                        || slice_eq_any(&chars, i - 2, &["BACHER", "MACHER"]))
                {
                    code.add_both("K");
                    i += 2;
                } else if i == 0 && slice_eq(&chars, i, "CAESAR") {
                    code.add_both("S");
                    i += 2;
                } else if slice_eq(&chars, i, "CHIA") {
                    code.add_both("K");
                    i += 2;
                } else if slice_eq(&chars, i, "CH") {
                    if i > 0 && slice_eq(&chars, i, "CHAE") {
                        code.add("K", "X");
                        i += 2;
                    } else if i == 0
                        && (slice_eq(&chars, i + 1, "HARAC")
                            || slice_eq(&chars, i + 1, "HARIS"))
                        || slice_eq_any(&chars, i + 1, &["HOR", "HYM", "HIA", "HEM"])
                    {
                        code.add_both("K");
                        i += 2;
                    } else if slice_eq_any(&chars, 0, &["VAN ", "VON "])
                        || slice_eq(&chars, 0, "SCH")
                        || slice_eq_any(&chars, i - 2, &["ORCHES", "ARCHIT", "ORCHID"])
                        || slice_eq_any(&chars, i + 2, &["T", "S"])
                        || (slice_eq_any(&chars, i - 1, &["A", "O", "U", "E"])
                            && slice_eq_any(&chars, i + 2, &["L", "R", "N", "M", "B", "H", "F", "V", "W"]))
                    {
                        code.add_both("K");
                        i += 2;
                    } else {
                        if i > 0 {
                            code.add("X", "K");
                        } else {
                            code.add_both("X");
                        }
                        i += 2;
                    }
                } else if slice_eq(&chars, i, "CZ")
                    && !slice_eq(&chars, i - 2, "WICZ")
                {
                    code.add("S", "X");
                    i += 2;
                } else if slice_eq(&chars, i + 1, "CIA") {
                    code.add_both("X");
                    i += 3;
                } else if slice_eq_any(&chars, i, &["CE", "CI", "CY"])
                    && !slice_eq_any(&chars, i, &["CIO", "CIE", "CIA"])
                {
                    code.add_both("S");
                    i += 2;
                } else {
                    code.add_both("K");
                    if slice_eq_any(&chars, i + 1, &[" C", " Q", " G"]) {
                        i += 3;
                    } else if slice_eq_any(&chars, i + 1, &["C", "K", "Q"])
                        && !slice_eq_any(&chars, i + 1, &["CE", "CI"])
                    {
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
            }

            'D' => {
                if slice_eq(&chars, i, "DG") {
                    if slice_eq_any(&chars, i + 2, &["I", "E", "Y"]) {
                        code.add_both("J");
                        i += 3;
                    } else {
                        code.add_both("TK");
                        i += 2;
                    }
                } else if slice_eq_any(&chars, i, &["DT", "DD"]) {
                    code.add_both("T");
                    i += 2;
                } else {
                    code.add_both("T");
                    i += 1;
                }
            }

            'F' => {
                code.add_both("F");
                i += if char_at(&chars, i + 1) == 'F' { 2 } else { 1 };
            }

            'G' => {
                if char_at(&chars, i + 1) == 'H' {
                    if i > 0 && !is_vowel(char_at(&chars, i - 1)) {
                        code.add_both("K");
                        i += 2;
                    } else if i == 0 {
                        if char_at(&chars, i + 2) == 'I' {
                            code.add_both("J");
                        } else {
                            code.add_both("K");
                        }
                        i += 2;
                    } else if (i > 1 && slice_eq_any(&chars, i - 2, &["B", "H", "D"]))
                        || (i > 2 && slice_eq_any(&chars, i - 3, &["B", "H", "D"]))
                        || (i > 3 && slice_eq_any(&chars, i - 4, &["B", "H"]))
                    {
                        i += 2;
                    } else {
                        if i > 2
                            && char_at(&chars, i - 1) == 'U'
                            && slice_eq_any(&chars, i - 3, &["C", "G", "L", "R", "T"])
                        {
                            code.add_both("F");
                        } else if i > 0 && char_at(&chars, i - 1) != 'I' {
                            code.add_both("K");
                        }
                        i += 2;
                    }
                } else if char_at(&chars, i + 1) == 'N' {
                    if i == 1 && is_vowel(chars[0]) {
                        code.add("KN", "N");
                    } else if !slice_eq(&chars, i + 2, "EY")
                        && char_at(&chars, i + 1) != 'Y'
                        && !slice_eq_any(&chars, 0, &["VAN ", "VON "])
                        && !slice_eq(&chars, 0, "SCH")
                    {
                        code.add("N", "KN");
                    } else {
                        code.add_both("KN");
                    }
                    i += 2;
                } else if slice_eq(&chars, i + 1, "LI")
                    && !slice_eq_any(&chars, 0, &["VAN ", "VON "])
                    && !slice_eq(&chars, 0, "SCH")
                {
                    code.add("KL", "L");
                    i += 2;
                } else if i == 0
                    && (char_at(&chars, i + 1) == 'Y'
                        || slice_eq_any(
                            &chars,
                            i + 1,
                            &["ES", "EP", "EB", "EL", "EY", "IB", "IL", "IN", "IE", "EI", "ER"],
                        ))
                {
                    code.add("K", "J");
                    i += 2;
                } else if (slice_eq(&chars, i + 1, "ER")
                    || char_at(&chars, i + 1) == 'Y')
                    && !slice_eq_any(&chars, 0, &["DANGER", "RANGER", "MANGER"])
                    && !slice_eq_any(&chars, i - 1, &["E", "I"])
                    && !slice_eq_any(&chars, i - 1, &["RGY", "OGY"])
                {
                    code.add("K", "J");
                    i += 2;
                } else if slice_eq_any(&chars, i + 1, &["E", "I", "Y"])
                    || slice_eq_any(&chars, i - 1, &["AGGI", "OGGI"])
                {
                    if slice_eq_any(&chars, 0, &["VAN ", "VON "])
                        || slice_eq(&chars, 0, "SCH")
                        || slice_eq(&chars, i + 1, "ET")
                    {
                        code.add_both("K");
                    } else if slice_eq_any(&chars, i + 1, &["IER"]) {
                        code.add_both("J");
                    } else {
                        code.add("J", "K");
                    }
                    i += 2;
                } else {
                    code.add_both("K");
                    i += if char_at(&chars, i + 1) == 'G' { 2 } else { 1 };
                }
            }

            'H' => {
                if (i == 0 || is_vowel(char_at(&chars, i - 1)))
                    && is_vowel(char_at(&chars, i + 1))
                {
                    code.add_both("H");
                    i += 2;
                } else {
                    i += 1;
                }
            }

            'J' => {
                if slice_eq(&chars, i, "JOSE") || slice_eq(&chars, 0, "SAN ") {
                    if (i == 0 && char_at(&chars, i + 4) == ' ')
                        || slice_eq(&chars, 0, "SAN ")
                    {
                        code.add_both("H");
                    } else {
                        code.add("J", "H");
                    }
                    i += 1;
                } else {
                    if i == 0 && !slice_eq(&chars, i, "JOSE") {
                        code.add("J", "A");
                    } else if is_vowel(char_at(&chars, i - 1))
                        && !slice_eq_any(&chars, 0, &["VAN ", "VON "])
                        && (char_at(&chars, i + 1) == 'A' || char_at(&chars, i + 1) == 'O')
                    {
                        code.add("J", "H");
                    } else if i == len - 1 {
                        code.add("J", "");
                    } else if !slice_eq_any(&chars, i + 1, &["L", "T", "K", "S", "N", "M", "B", "Z"])
                        && !slice_eq_any(&chars, i - 1, &["S", "K", "L"])
                    {
                        code.add_both("J");
                    }
                    i += if char_at(&chars, i + 1) == 'J' { 2 } else { 1 };
                }
            }

            'K' => {
                code.add_both("K");
                i += if char_at(&chars, i + 1) == 'K' { 2 } else { 1 };
            }

            'L' => {
                if char_at(&chars, i + 1) == 'L' {
                    if (i == len - 3
                        && slice_eq_any(&chars, i - 1, &["ILLO", "ILLA", "ALLE"]))
                        || ((slice_eq_any(&chars, len - 2, &["AS", "OS"])
                            || slice_eq_any(&chars, len - 1, &["A", "O"]))
                            && slice_eq(&chars, i - 1, "ALLE"))
                    {
                        code.add("L", "");
                        i += 2;
                    } else {
                        code.add_both("L");
                        i += 2;
                    }
                } else {
                    code.add_both("L");
                    i += 1;
                }
            }

            'M' => {
                if (slice_eq(&chars, i - 1, "UMB")
                    && (i + 1 == len - 1 || slice_eq(&chars, i + 2, "ER")))
                    || char_at(&chars, i + 1) == 'M'
                {
                    code.add_both("M");
                    i += 2;
                } else {
                    code.add_both("M");
                    i += 1;
                }
            }

            'N' => {
                code.add_both("N");
                i += if char_at(&chars, i + 1) == 'N' { 2 } else { 1 };
            }

            'P' => {
                if char_at(&chars, i + 1) == 'H' {
                    code.add_both("F");
                    i += 2;
                } else {
                    code.add_both("P");
                    i += if slice_eq_any(&chars, i + 1, &["P", "B"]) { 2 } else { 1 };
                }
            }

            'Q' => {
                code.add_both("K");
                i += if char_at(&chars, i + 1) == 'Q' { 2 } else { 1 };
            }

            'R' => {
                if i == len - 1
                    && !slice_eq_any(&chars, 0, &["VAN ", "VON "])
                    && !slice_eq(&chars, 0, "SCH")
                    && slice_eq(&chars, i - 2, "IER")
                {
                    code.add("", "R");
                } else {
                    code.add_both("R");
                }
                i += if char_at(&chars, i + 1) == 'R' { 2 } else { 1 };
            }

            'S' => {
                if slice_eq_any(&chars, i - 1, &["ISL", "YSL"]) {
                    i += 1;
                } else if i == 0 && slice_eq(&chars, i, "SUGAR") {
                    code.add("X", "S");
                    i += 1;
                } else if slice_eq(&chars, i, "SH") {
                    code.add_both("X");
                    i += 2;
                } else if slice_eq_any(&chars, i, &["SIO", "SIA"]) {
                    if !slice_eq_any(&chars, 0, &["VAN ", "VON "]) {
                        code.add("S", "X");
                    } else {
                        code.add_both("S");
                    }
                    i += 3;
                } else if (i == 0 && slice_eq_any(&chars, i + 1, &["M", "N", "L", "W"]))
                    || slice_eq(&chars, i + 1, "Z")
                {
                    code.add("S", "X");
                    i += if slice_eq(&chars, i + 1, "Z") { 2 } else { 1 };
                } else if slice_eq(&chars, i, "SC") {
                    if char_at(&chars, i + 2) == 'H' {
                        if slice_eq_any(
                            &chars,
                            i + 3,
                            &["OO", "ER", "EN", "UY", "ED", "EM"],
                        ) {
                            code.add("SK", "X");
                        } else if i == 0 && !is_vowel(char_at(&chars, 3)) && char_at(&chars, 3) != 'W' {
                            code.add("X", "S");
                        } else {
                            code.add_both("X");
                        }
                        i += 3;
                    } else if slice_eq_any(&chars, i + 2, &["I", "E", "Y"]) {
                        code.add_both("S");
                        i += 3;
                    } else {
                        code.add_both("SK");
                        i += 3;
                    }
                } else {
                    if i == len - 1
                        && slice_eq_any(&chars, i - 2, &["AI", "OI"])
                    {
                        code.add("", "S");
                    } else {
                        code.add_both("S");
                    }
                    i += if slice_eq_any(&chars, i + 1, &["S", "Z"]) { 2 } else { 1 };
                }
            }

            'T' => {
                if slice_eq(&chars, i, "TION") || slice_eq_any(&chars, i, &["TIA", "TCH"]) {
                    code.add_both("X");
                    i += 3;
                } else if slice_eq(&chars, i, "TH") || slice_eq(&chars, i, "TTH") {
                    if slice_eq_any(&chars, i + 2, &["OM", "AM"])
                        || slice_eq_any(&chars, 0, &["VAN ", "VON "])
                        || slice_eq(&chars, 0, "SCH")
                    {
                        code.add_both("T");
                    } else {
                        code.add("0", "T");
                    }
                    i += 2;
                } else {
                    code.add_both("T");
                    i += if slice_eq_any(&chars, i + 1, &["T", "D"]) { 2 } else { 1 };
                }
            }

            'V' => {
                code.add_both("F");
                i += if char_at(&chars, i + 1) == 'V' { 2 } else { 1 };
            }

            'W' => {
                if slice_eq(&chars, i, "WR") {
                    code.add_both("R");
                    i += 2;
                } else {
                    if i == 0 && (is_vowel(char_at(&chars, i + 1)) || slice_eq(&chars, i, "WH")) {
                        if is_vowel(char_at(&chars, i + 1)) {
                            code.add("A", "F");
                        } else {
                            code.add_both("A");
                        }
                        i += 1;
                    } else if (i == len - 1 && is_vowel(char_at(&chars, i - 1)))
                        || slice_eq_any(
                            &chars,
                            i - 1,
                            &["EWSKI", "EWSKY", "OWSKI", "OWSKY"],
                        )
                        || slice_eq(&chars, 0, "SCH")
                    {
                        code.add("", "F");
                        i += 1;
                    } else if slice_eq_any(&chars, i, &["WICZ", "WITZ"]) {
                        code.add("TS", "FX");
                        i += 4;
                    } else {
                        i += 1;
                    }
                }
            }

            'X' => {
                if !(i == len - 1
                    && (slice_eq_any(&chars, i - 3, &["IAU", "EAU"])
                        || slice_eq_any(&chars, i - 2, &["AU", "OU"])))
                {
                    code.add_both("KS");
                }
                i += if slice_eq_any(&chars, i + 1, &["C", "X"]) { 2 } else { 1 };
            }

            'Z' => {
                if char_at(&chars, i + 1) == 'H' {
                    code.add_both("J");
                    i += 2;
                } else {
                    if slice_eq_any(&chars, i + 1, &["ZO", "ZI", "ZA"])
                        || (i > 0 && char_at(&chars, i - 1) != 'T' && i == len - 1)
                    {
                        code.add("S", "TS");
                    } else {
                        code.add_both("S");
                    }
                    i += if char_at(&chars, i + 1) == 'Z' { 2 } else { 1 };
                }
            }

            _ => { i += 1; }
        }
    }

    code
}

/// Check if two names are phonetically similar
pub fn phonetic_match(a: &str, b: &str) -> bool {
    let code_a = double_metaphone(a);
    let code_b = double_metaphone(b);

    code_a.primary   == code_b.primary   ||
    code_a.primary   == code_b.alternate ||
    code_a.alternate == code_b.primary   ||
    code_a.alternate == code_b.alternate
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mohammed_variants() {
        let codes: Vec<MetaphoneCode> = vec![
            "MOHAMMED", "MUHAMMAD", "MOHAMMAD", "MOHAMED",
            "MUHAMMED", "MOHAMAD",
        ].iter().map(|n| double_metaphone(n)).collect();

        // All should share a primary or alternate code
        let first = &codes[0];
        for code in &codes[1..] {
            assert!(
                code.primary == first.primary ||
                code.alternate == first.primary ||
                code.primary == first.alternate,
                "Failed: {:?} vs {:?}", first, code
            );
        }
    }

    #[test]
    fn test_bin_laden_variants() {
        assert!(phonetic_match("BIN LADEN", "BIN LADIN"));
        assert!(phonetic_match("OSAMA", "USAMA"));
    }
}
