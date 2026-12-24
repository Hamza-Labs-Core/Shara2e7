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

/// The next one of capitals, small letters and capitals at the words, for all
/// of these texts. One that changes nothing is left out, as capitals at the
/// words of "25kg".
pub fn next_case(texts: &[&[TextParagraph]]) -> Case {
    let any = |is: fn(char) -> bool| texts.iter().any(|lines| letters(lines).any(is));
    let round = [Case::Upper, Case::Lower, Case::Words];
    let from = match (any(char::is_lowercase), any(char::is_uppercase)) {
        (false, true) => 1,
        (true, false) => 2,
        _ => 0,
    };
    let changes = |case: &Case| {
        texts.iter().copied().flatten().any(|line| {
            let mut next = line.clone();
            change_case(&mut next, *case);
            next.runs != line.runs
        })
    };
    let mut next = (from..from + round.len()).map(|i| round[i % round.len()]);
    next.find(changes).unwrap_or(round[from])
}

fn letters(lines: &[TextParagraph]) -> impl Iterator<Item = char> + '_ {
    lines
        .iter()
        .flat_map(|line| &line.runs)
        .flat_map(|run| run.text.chars())
}

/// The small or capital form of a letter. One that would become several, as
/// ß, stays as it is, so that going round does not change the spelling.
fn alone(c: char, mut other: impl Iterator<Item = char>) -> char {
    match (other.next(), other.next()) {
        (Some(one), None) => one,
        _ => c,
    }
}

fn capital(c: char) -> char {
    alone(c, c.to_uppercase())
}

/// The small form of a letter in a word. A sigma at the end of one is another
/// letter.
fn small(before: Option<char>, c: char, after: Option<char>) -> char {
    let letter = |c: Option<char>| c.is_some_and(char::is_alphabetic);
    match c {
        // Without a second dot on the i.
        'İ' => 'i',
        'Σ' if letter(before) && !letter(after) => 'ς',
        _ => alone(c, c.to_lowercase()),
    }
}

/// Give a paragraph this case. A word or a sentence can go on from one run to
/// the next.
pub fn change_case(line: &mut TextParagraph, case: Case) {
    let all: Vec<char> = line.runs.iter().flat_map(|run| run.text.chars()).collect();
    let small = |i: usize| {
        let before = i.checked_sub(1).map(|i| all[i]);
        small(before, all[i], all.get(i + 1).copied())
    };
    // The next letter is the first one of its word or sentence.
    let mut first = true;
    // After the end of a sentence, which a space has to follow.
    let mut ended = false;
    let mut changed = |i: usize| {
        let c = all[i];
        match case {
            Case::Lower => small(i),
            Case::Upper => capital(c),
            Case::Toggle if c.is_uppercase() => small(i),
            Case::Toggle => capital(c),
            Case::Sentence | Case::Words if c.is_alphanumeric() => {
                ended = false;
                if std::mem::take(&mut first) {
                    capital(small(i))
                } else {
                    small(i)
                }
            }
            Case::Words => {
                // As in "don't", and with a mark on a letter.
                first |=
                    c.is_whitespace() || matches!(c, '-' | '–' | '—' | '/' | '(' | '"' | '“' | '«');
                c
            }
            Case::Sentence => {
                if matches!(c, '.' | '!' | '?' | '؟' | '…') {
                    ended = true;
                } else if c.is_whitespace() {
                    first |= ended;
                }
                c
            }
        }
    };
    let mut at = 0;
    for run in &mut line.runs {
        let end = at + run.text.chars().count();
        run.text = (at..end).map(&mut changed).collect();
        at = end;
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
        // Greek has another small sigma at the end of a word.
        assert_eq!(cased(&["ΟΔΟ", "Σ ΣΑ", "Σ"], Case::Lower), "οδος σας");
        assert_eq!(cased(&["ميناء 12"], Case::Upper), "ميناء 12");
    }

    #[test]
    fn going_round_keeps_the_spelling() {
        assert_eq!(cased(&["Straße"], Case::Upper), "STRAßE");
        assert_eq!(cased(&["STRAßE"], Case::Words), "Straße");
        assert_eq!(cased(&["ßa ŉ"], Case::Words), "ßa ŉ");
        assert_eq!(cased(&["İstanbul"], Case::Lower), "istanbul");
        assert_eq!(cased(&["İstanbul"], Case::Words), "Istanbul");
        assert_eq!(cased(&["İSTANBUL"], Case::Toggle), "istanbul");
    }

    /// What the texts are after each of some presses of the key.
    fn round(texts: &[&str], presses: usize) -> Vec<String> {
        let mut texts: Vec<_> = texts
            .iter()
            .map(|text| [TextParagraph::plain(*text, 18., false)])
            .collect();
        (0..presses)
            .map(|_| {
                let all: Vec<&[TextParagraph]> = texts.iter().map(|text| &text[..]).collect();
                let next = next_case(&all);
                for text in &mut texts {
                    change_case(&mut text[0], next);
                }
                let now: Vec<_> = texts.iter().map(|text| text[0].plain_text()).collect();
                now.join("|")
            })
            .collect()
    }

    #[test]
    fn the_next_case_goes_round() {
        assert_eq!(
            round(&["Port said"], 4),
            ["PORT SAID", "port said", "Port Said", "PORT SAID"]
        );
        // A step that changes nothing is left out.
        assert_eq!(round(&["25kg"], 3), ["25KG", "25kg", "25KG"]);
        assert_eq!(
            round(&["Straße"], 4),
            ["STRAßE", "straße", "Straße", "STRAßE"]
        );
        // All of the texts count, and not the first one alone.
        assert_eq!(
            round(&["ميناء", "12", "Port"], 3),
            ["ميناء|12|PORT", "ميناء|12|port", "ميناء|12|Port"]
        );
        assert_eq!(round(&["ميناء"], 1), ["ميناء"]);
        assert!(has_case(&[TextParagraph::plain("ميناء a", 18., false)]));
        assert!(!has_case(&[TextParagraph::plain("ميناء 12", 18., false)]));
    }
}
