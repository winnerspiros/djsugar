//! Greek written in Latin letters as the catalogues spell it ("Κατερίνα Λιόλιου" is "Katerina Lioliou"):
//! Deezer and Apple Music know most Greek songs only so.

/// `s` with its Greek letters spelled in Latin, accents dropped; the rest as it was.
pub fn latin(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        let upper = c.is_uppercase();
        let lower = c.to_lowercase().next().unwrap_or(c);
        let next = chars.peek().map(|n| n.to_lowercase().next().unwrap_or(*n));
        let pair = match (lower, next) {
            ('ο' | 'ό', Some('υ' | 'ύ')) => Some("ou"),
            ('μ', Some('π')) if out.is_empty() || out.ends_with(' ') => Some("b"),
            _ => None,
        };
        let spelled = if let Some(p) = pair {
            chars.next();
            p
        } else {
            match lower {
                'α' | 'ά' => "a",
                'β' => "v",
                'γ' => "g",
                'δ' => "d",
                'ε' | 'έ' => "e",
                'ζ' => "z",
                'η' | 'ή' => "i",
                'θ' => "th",
                'ι' | 'ί' | 'ϊ' | 'ΐ' => "i",
                'κ' => "k",
                'λ' => "l",
                'μ' => "m",
                'ν' => "n",
                'ξ' => "x",
                'ο' | 'ό' => "o",
                'π' => "p",
                'ρ' => "r",
                'σ' | 'ς' => "s",
                'τ' => "t",
                'υ' | 'ύ' | 'ϋ' | 'ΰ' => "y",
                'φ' => "f",
                'χ' => "h",
                'ψ' => "ps",
                'ω' | 'ώ' => "o",
                _ => {
                    out.push(c);
                    continue;
                }
            }
        };
        let mut letters = spelled.chars();
        if let Some(first) = letters.next() {
            if upper {
                out.extend(first.to_uppercase());
            } else {
                out.push(first);
            }
            out.extend(letters);
        }
    }
    out
}

/// A name for comparing: in Latin letters, lower case, letters and digits alone ("ch" as Greeklish's "h").
pub fn bare(s: &str) -> String {
    latin(s).chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>().replace("ch", "h")
}

#[cfg(test)]
mod tests {
    #[test]
    fn greek_is_spelled_as_the_catalogues_do() {
        assert_eq!(super::latin("Κατερίνα Λιόλιου - Λογαριασμός"), "Katerina Lioliou - Logariasmos");
        assert_eq!(super::bare("Δεν Έχει Να Πάει Πουθενά"), super::bare("Den Ehei Na Paei Pouthena"));
    }
}
