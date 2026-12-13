// Spell out numbers for text voices. espeak voices get this from espeak-ng,
// but a text voice (like uk_UA-ukrainian_tts) reads characters and has no
// digits in its alphabet, so "+5" would be dropped. Only Ukrainian for now:
// it's the only bundled text voice.

const ONES: [&str; 20] = [
    "нуль", "один", "два", "три", "чотири", "п'ять", "шість", "сім", "вісім", "дев'ять",
    "десять", "одинадцять", "дванадцять", "тринадцять", "чотирнадцять", "п'ятнадцять",
    "шістнадцять", "сімнадцять", "вісімнадцять", "дев'ятнадцять",
];
const TENS: [&str; 10] = [
    "", "", "двадцять", "тридцять", "сорок", "п'ятдесят", "шістдесят", "сімдесят", "вісімдесят",
    "дев'яносто",
];
const HUNDREDS: [&str; 10] = [
    "", "сто", "двісті", "триста", "чотириста", "п'ятсот", "шістсот", "сімсот", "вісімсот",
    "дев'ятсот",
];

// 1..=999 as words; `feminine` for "одна/дві" before "тисяча"
fn below_thousand(n: u64, feminine: bool, out: &mut Vec<&'static str>) {
    if n >= 100 {
        out.push(HUNDREDS[(n / 100) as usize]);
    }
    let rest = n % 100;
    if rest >= 20 {
        out.push(TENS[(rest / 10) as usize]);
    }
    let unit = if rest >= 20 { rest % 10 } else { rest };
    match unit {
        0 => {}
        1 if feminine => out.push("одна"),
        2 if feminine => out.push("дві"),
        u => out.push(ONES[u as usize]),
    }
}

fn plural(n: u64, one: &'static str, few: &'static str, many: &'static str) -> &'static str {
    let (d, dd) = (n % 10, n % 100);
    if (11..=14).contains(&dd) {
        many
    } else if d == 1 {
        one
    } else if (2..=4).contains(&d) {
        few
    } else {
        many
    }
}

pub fn uk_number(n: u64) -> String {
    if n == 0 {
        return ONES[0].to_string();
    }
    let mut words = Vec::new();
    let millions = n / 1_000_000;
    let thousands = (n / 1000) % 1000;
    let rest = n % 1000;
    if millions > 0 {
        if millions >= 1000 {
            // beyond what Jarvis needs to say: read the digits
            return n.to_string().chars().map(|c| ONES[c.to_digit(10).unwrap() as usize]).collect::<Vec<_>>().join(" ");
        }
        below_thousand(millions, false, &mut words);
        words.push(plural(millions, "мільйон", "мільйони", "мільйонів"));
    }
    if thousands > 0 {
        below_thousand(thousands, true, &mut words);
        words.push(plural(thousands, "тисяча", "тисячі", "тисяч"));
    }
    below_thousand(rest, false, &mut words);
    words.join(" ")
}

/// Replace numbers in Ukrainian text with words: "+5" -> "плюс п'ять",
/// "-3,5" -> "мінус три кома п'ять", "1 000" stays two numbers.
pub fn expand_uk(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() * 2);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let starts_word = i == 0 || !chars[i - 1].is_alphanumeric();
        let sign = matches!(c, '+' | '-' | '−')
            && starts_word
            && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit());
        if sign {
            out.push_str(if c == '+' { "плюс " } else { "мінус " });
            i += 1;
            continue;
        }
        if c.is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            out.push_str(&read_digits(&chars[start..i]));
            // decimal part: "3,5" or "3.5"
            if i + 1 < chars.len() && matches!(chars[i], ',' | '.') && chars[i + 1].is_ascii_digit() {
                i += 1;
                let frac = i;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
                out.push_str(" кома ");
                // digit by digit, so "3,05" and "3,5" don't sound the same
                let words: Vec<&str> =
                    chars[frac..i].iter().map(|c| ONES[c.to_digit(10).unwrap() as usize]).collect();
                out.push_str(&words.join(" "));
            }
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

fn read_digits(digits: &[char]) -> String {
    let s: String = digits.iter().collect();
    match s.parse::<u64>() {
        Ok(n) if s.len() <= 9 => uk_number(n),
        _ => digits.iter().map(|c| ONES[c.to_digit(10).unwrap() as usize]).collect::<Vec<_>>().join(" "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(uk_number(5), "п'ять");
        assert_eq!(uk_number(15), "п'ятнадцять");
        assert_eq!(uk_number(21), "двадцять один");
        assert_eq!(uk_number(100), "сто");
        assert_eq!(uk_number(342), "триста сорок два");
        assert_eq!(uk_number(1000), "одна тисяча");
        assert_eq!(uk_number(2024), "дві тисячі двадцять чотири");
        assert_eq!(uk_number(5000), "п'ять тисяч");
        assert_eq!(uk_number(12_000), "дванадцять тисяч");
        assert_eq!(uk_number(2_000_000), "два мільйони");
    }

    #[test]
    fn weather_text() {
        assert_eq!(expand_uk("Київ: Ясно, +15 градусів"), "Київ: Ясно, плюс п'ятнадцять градусів");
        assert_eq!(expand_uk("-3,5 градуса"), "мінус три кома п'ять градуса");
        assert_eq!(expand_uk("3.05"), "три кома нуль п'ять");
        assert_eq!(expand_uk("3,05"), "три кома нуль п'ять");
        assert_eq!(expand_uk("2,75"), "два кома сім п'ять");
        assert_eq!(expand_uk("зараз 0 градусів"), "зараз нуль градусів");
        // a hyphen inside a word is not a minus
        assert_eq!(expand_uk("Івано-Франківськ"), "Івано-Франківськ");
        assert_eq!(expand_uk("без чисел"), "без чисел");
    }
}
