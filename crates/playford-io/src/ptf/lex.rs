//! Splits one line of PTF into tokens. PTF is line-oriented: every header, global
//! line and music line fits on one line, so errors always have a line and column.

use super::PtfError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Tok {
    /// A run of letters, digits and `# . / - ! _ + ♯ ♭`: keywords, pitches, values,
    /// numbers, ranges, aliases.
    Word(String),
    /// A double-quoted string, with `\"` and `\\` unescaped.
    Str(String),
    Bar,
    Colon,
    Lt,
    Gt,
    LBrack,
    RBrack,
    LBrace,
    RBrace,
    Tilde,
    At,
    LParen,
    RParen,
}

impl Tok {
    pub(crate) fn describe(&self) -> String {
        match self {
            Tok::Word(w) => format!("{w:?}"),
            Tok::Str(s) => format!("the string {s:?}"),
            Tok::Bar => "\"|\"".into(),
            Tok::Colon => "\":\"".into(),
            Tok::Lt => "\"<\"".into(),
            Tok::Gt => "\">\"".into(),
            Tok::LBrack => "\"[\"".into(),
            Tok::RBrack => "\"]\"".into(),
            Tok::LBrace => "\"{\"".into(),
            Tok::RBrace => "\"}\"".into(),
            Tok::Tilde => "\"~\"".into(),
            Tok::At => "\"@\"".into(),
            Tok::LParen => "\"(\"".into(),
            Tok::RParen => "\")\"".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Token {
    pub tok: Tok,
    /// 1-based column, counted in characters.
    pub col: usize,
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || matches!(c, '#' | '.' | '/' | '-' | '!' | '_' | '+' | '=' | '♯' | '♭')
}

/// Tokenizes one line. A `%` outside a string starts a comment.
#[cfg(test)]
pub(crate) fn lex_line(text: &str, line: usize) -> Result<Vec<Token>, PtfError> {
    lex_line_in(text, line, false)
}

/// In a harmony line, chord symbols and Roman numerals may hold parentheses and signs
/// such as ø, ° and Δ (`Cm(maj7)`, `viiø7`, `I(add9)`), so those are word characters.
fn is_harmony_word_char(c: char) -> bool {
    // `=` joins a symbol to its numeral; `♯` and `♭` are word characters everywhere.
    playford_core::is_symbol_char(c) || c == '='
}

pub(crate) fn lex_line_in(text: &str, line: usize, harmony: bool) -> Result<Vec<Token>, PtfError> {
    let word_char = if harmony {
        is_harmony_word_char
    } else {
        is_word_char
    };
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let col = i + 1;
        let single = match c {
            '|' => Some(Tok::Bar),
            ':' => Some(Tok::Colon),
            '<' => Some(Tok::Lt),
            '>' => Some(Tok::Gt),
            '[' => Some(Tok::LBrack),
            ']' => Some(Tok::RBrack),
            '{' => Some(Tok::LBrace),
            '}' => Some(Tok::RBrace),
            '~' => Some(Tok::Tilde),
            '@' => Some(Tok::At),
            '(' => Some(Tok::LParen),
            ')' => Some(Tok::RParen),
            _ => None,
        };
        let single = single.filter(|_| !(harmony && (c == '(' || c == ')')));
        if let Some(tok) = single {
            out.push(Token { tok, col });
            i += 1;
        } else if c == '%' {
            break;
        } else if c.is_whitespace() {
            i += 1;
        } else if c == '"' {
            let mut s = String::new();
            i += 1;
            loop {
                match chars.get(i) {
                    None => {
                        return Err(PtfError::at(line, col, "this string is never closed")
                            .hint("strings end with a \" on the same line"));
                    }
                    Some('"') => {
                        i += 1;
                        break;
                    }
                    Some('\\') => {
                        match chars.get(i + 1) {
                            Some('"') => s.push('"'),
                            Some('\\') => s.push('\\'),
                            _ => {
                                return Err(PtfError::at(
                                    line,
                                    i + 1,
                                    "unknown escape in a string",
                                )
                                .hint("the escapes are \\\" and \\\\"));
                            }
                        }
                        i += 2;
                    }
                    Some(&ch) => {
                        s.push(ch);
                        i += 1;
                    }
                }
            }
            out.push(Token {
                tok: Tok::Str(s),
                col,
            });
        } else if word_char(c) {
            let start = i;
            while i < chars.len() && word_char(chars[i]) {
                i += 1;
            }
            out.push(Token {
                tok: Tok::Word(chars[start..i].iter().collect()),
                col,
            });
        } else {
            return Err(PtfError::at(
                line,
                col,
                format!("unexpected character {c:?}"),
            ));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(s: &str) -> Vec<Tok> {
        lex_line(s, 1).unwrap().into_iter().map(|t| t.tok).collect()
    }

    #[test]
    fn events_and_ids() {
        assert_eq!(
            toks("| <G4~ B4@n3>:2.@e2 r!:4 | % note"),
            vec![
                Tok::Bar,
                Tok::Lt,
                Tok::Word("G4".into()),
                Tok::Tilde,
                Tok::Word("B4".into()),
                Tok::At,
                Tok::Word("n3".into()),
                Tok::Gt,
                Tok::Colon,
                Tok::Word("2.".into()),
                Tok::At,
                Tok::Word("e2".into()),
                Tok::Word("r!".into()),
                Tok::Colon,
                Tok::Word("4".into()),
                Tok::Bar,
            ]
        );
    }

    #[test]
    fn strings() {
        assert_eq!(
            toks(r#"title "A \"b\" % c""#),
            vec![Tok::Word("title".into()), Tok::Str("A \"b\" % c".into())]
        );
        assert!(lex_line("title \"open", 1).is_err());
    }
}
