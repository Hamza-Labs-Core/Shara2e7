// SPDX-License-Identifier: MPL-2.0
//! Small and capital letters. Letters without them, as in Arabic, stay.
use super::TextParagraph;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Case {
    /// The first letter of each sentence is a capital.
    Sentence,
    Lower,
    Upper,
    /// The first letter of each word is a capital.
    Words,
    /// Capitals become small and small letters capitals.
    Toggle,
}

/// Whether there are letters that can be small or capital.
pub fn has_case(lines: &[TextParagraph]) -> bool {
    letters(lines).any(|c| c.is_lowercase() || c.is_uppercase())
}

/// The next one of capitals, small letters and capitals at the words.
pub fn next_case(lines: &[TextParagraph]) -> Case {
    let small = letters(lines).any(char::is_lowercase);
    let capital = letters(lines).any(char::is_uppercase);
    match (small, capital) {
        (false, true) => Case::Lower,
        (true, false) => Case::Words,
        _ => Case::Upper,
    }
}

fn letters(lines: &[TextParagraph]) -> impl Iterator<Item = char> + '_ {
    lines
        .iter()
        .flat_map(|line| &line.runs)
        .flat_map(|run| run.text.chars())
}

/// Give a paragraph this case. A word or a sentence can go on from one run to
/// the next.
pub fn change_case(line: &mut TextParagraph, case: Case) {
    // The next letter is the first one of its word or sentence.
    let mut first = true;
    // After the end of a sentence, which a space has to follow.
    let mut ended = false;
    for run in &mut line.runs {
        let text = &run.text;
        run.text = match case {
            Case::Lower => text.to_lowercase(),
            Case::Upper => text.to_uppercase(),
            Case::Toggle => {
                let mut out = String::with_capacity(text.len());
                for c in text.chars() {
                    if c.is_uppercase() {
                        out.extend(c.to_lowercase());
                    } else {
                        out.extend(c.to_uppercase());
                    }
                }
                out
            }
            Case::Sentence | Case::Words => {
                let mut out = String::with_capacity(text.len());
                for c in text.to_lowercase().chars() {
                    if c.is_alphanumeric() {
                        if first {
                            out.extend(c.to_uppercase());
                        } else {
                            out.push(c);
                        }
                        (first, ended) = (false, false);
                        continue;
                    }
                    out.push(c);
                    if case == Case::Words {
                        // As in "don't", and with a mark on a letter.
                        first |= c.is_whitespace()
                            || matches!(c, '-' | '–' | '—' | '/' | '(' | '"' | '“' | '«');
                    } else if matches!(c, '.' | '!' | '?' | '؟' | '…') {
                        ended = true;
                    } else if c.is_whitespace() {
                        first |= ended;
                    }
                }
                out
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::TextRun;

    fn cased(runs: &[&str], case: Case) -> String {
        let mut line = TextParagraph::plain("", 18., false);
        line.runs = runs.iter().map(|text| TextRun::plain(*text, 18.)).collect();
        change_case(&mut line, case);
        assert_eq!(line.runs.len(), runs.len());
        line.plain_text()
    }

    #[test]
    fn words_and_sentences_go_on_across_runs() {
        let runs = ["don't sto", "P at PORT said. it's 3.5 ", "km! ميناء open"];
        assert_eq!(
            cased(&runs, Case::Words),
            "Don't Stop At Port Said. It's 3.5 Km! ميناء Open"
        );
        assert_eq!(
            cased(&runs, Case::Sentence),
            "Don't stop at port said. It's 3.5 km! ميناء open"
        );
        assert_eq!(
            cased(&runs, Case::Lower),
            "don't stop at port said. it's 3.5 km! ميناء open"
        );
        assert_eq!(
            cased(&runs, Case::Upper),
            "DON'T STOP AT PORT SAID. IT'S 3.5 KM! ميناء OPEN"
        );
        assert_eq!(cased(&["Port SAID"], Case::Toggle), "pORT said");
        assert_eq!(cased(&["straße"], Case::Upper), "STRASSE");
        assert_eq!(cased(&["ميناء 12"], Case::Upper), "ميناء 12");
    }

    #[test]
    fn the_next_case_goes_round() {
        let mut lines = [TextParagraph::plain("Port said", 18., false)];
        let mut seen = vec![];
        for _ in 0..4 {
            let next = next_case(&lines);
            change_case(&mut lines[0], next);
            seen.push(lines[0].plain_text());
        }
        assert_eq!(seen, ["PORT SAID", "port said", "Port Said", "PORT SAID"]);
        assert!(has_case(&lines));
        assert!(!has_case(&[TextParagraph::plain("ميناء 12", 18., false)]));
    }
}
