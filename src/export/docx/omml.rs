//! Pure-Rust LaTeX math → Office Math Markup Language (OMML) converter.
//!
//! Translates LaTeX math expressions into native Word/LibreOffice `<m:oMath>` /
//! `<m:oMathPara>` XML trees so equations remain natively editable in `.docx` documents.
//! If an expression contains an unsupported macro or malformed syntax, [`latex_to_omml`]
//! returns `Err(...)` so the DOCX exporter can fall back cleanly to a high-DPI rendered
//! math image via [`crate::math::MathEngine`].

use crate::math::engine::preprocess_latex_math;

/// XML-escapes text content or attribute values for OOXML / OMML.
pub fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Converts a LaTeX math string into an OMML `<m:oMath>` (inline) or `<m:oMathPara>` (display)
/// XML fragment.
pub fn latex_to_omml(latex: &str, display: bool) -> Result<String, String> {
    let trimmed = latex.trim();
    if trimmed.is_empty() {
        return Err("empty math expression".to_string());
    }
    let normalized = preprocess_latex_math(trimmed);
    let tokens = tokenize(&normalized)?;
    let mut parser = Parser::new(&tokens);
    let nodes = parser.parse_seq(&[])?;
    if parser.pos < parser.tokens.len() {
        return Err(format!("unexpected trailing token: {:?}", parser.tokens[parser.pos]));
    }
    let mut inner = String::new();
    emit_nodes(&nodes, display, &mut inner);
    if display {
        Ok(format!("<m:oMathPara><m:oMath>{inner}</m:oMath></m:oMathPara>"))
    } else {
        Ok(format!("<m:oMath>{inner}</m:oMath>"))
    }
}

// ── Tokenizer ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Caret,
    Underscore,
    Ampersand,
    Newline, // `\\`
    Cmd(String),
    Char(char),
    Space,
}

fn tokenize(input: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = input.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        match ch {
            '%' => {
                // LaTeX line comment
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '{' => {
                tokens.push(Token::LBrace);
                i += 1;
            }
            '}' => {
                tokens.push(Token::RBrace);
                i += 1;
            }
            '[' => {
                tokens.push(Token::LBracket);
                i += 1;
            }
            ']' => {
                tokens.push(Token::RBracket);
                i += 1;
            }
            '^' => {
                tokens.push(Token::Caret);
                i += 1;
            }
            '_' => {
                tokens.push(Token::Underscore);
                i += 1;
            }
            '&' => {
                tokens.push(Token::Ampersand);
                i += 1;
            }
            c if c.is_whitespace() => {
                while i < chars.len() && chars[i].is_whitespace() {
                    i += 1;
                }
                tokens.push(Token::Space);
            }
            '\\' => {
                i += 1;
                if i >= chars.len() {
                    return Err("trailing backslash".to_string());
                }
                if chars[i] == '\\' {
                    tokens.push(Token::Newline);
                    i += 1;
                } else if chars[i].is_ascii_alphabetic() {
                    let start = i;
                    while i < chars.len() && chars[i].is_ascii_alphabetic() {
                        i += 1;
                    }
                    let name: String = chars[start..i].iter().collect();
                    tokens.push(Token::Cmd(name));
                } else {
                    let sym = chars[i].to_string();
                    tokens.push(Token::Cmd(sym));
                    i += 1;
                }
            }
            other => {
                tokens.push(Token::Char(other));
                i += 1;
            }
        }
    }
    Ok(tokens)
}

// ── AST ──────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextStyle {
    Math,
    Normal,
    Bold,
    Italic,
    SansSerif,
    Monospace,
    DoubleStruck,
    Script,
    Fraktur,
}

#[derive(Debug, Clone)]
enum Node {
    Run {
        text: String,
        style: TextStyle,
    },
    Frac {
        num: Vec<Node>,
        den: Vec<Node>,
        no_bar: bool,
    },
    Rad {
        deg: Option<Vec<Node>>,
        body: Vec<Node>,
    },
    Script {
        base: Box<Node>,
        sub: Option<Vec<Node>>,
        sup: Option<Vec<Node>>,
    },
    Nary {
        chr: String,
        sub: Option<Vec<Node>>,
        sup: Option<Vec<Node>>,
        body: Vec<Node>,
        und_ovr: bool,
    },
    LimLow {
        base: Vec<Node>,
        lim: Vec<Node>,
    },
    Delim {
        beg: String,
        end: String,
        body: Vec<Node>,
    },
    Matrix {
        rows: Vec<Vec<Vec<Node>>>,
        beg: Option<String>,
        end: Option<String>,
    },
    EqArr {
        rows: Vec<Vec<Node>>,
    },
    Accent {
        chr: String,
        body: Vec<Node>,
    },
    Bar {
        top: bool,
        body: Vec<Node>,
    },
    Group(Vec<Node>),
}

// ── Recursive-Descent Parser ─────────────────────────────────────────────────

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(tokens: &'a [Token]) -> Self {
        Self { tokens, pos: 0 }
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn skip_spaces(&mut self) {
        while matches!(self.peek(), Some(Token::Space)) {
            self.pos += 1;
        }
    }

    fn parse_seq(&mut self, stop_cmds: &[&str]) -> Result<Vec<Node>, String> {
        let mut out = Vec::new();
        while self.pos < self.tokens.len() {
            match self.peek().unwrap() {
                Token::RBrace => break,
                Token::Ampersand | Token::Newline if !stop_cmds.is_empty() => break,
                Token::Cmd(name) if stop_cmds.contains(&name.as_str()) => break,
                Token::Space => {
                    self.pos += 1;
                }
                _ => {
                    let atom = self.parse_scripted_atom(stop_cmds)?;
                    out.push(atom);
                }
            }
        }
        Ok(out)
    }

    fn parse_scripted_atom(&mut self, stop_cmds: &[&str]) -> Result<Node, String> {
        let base = self.parse_atom(stop_cmds)?;

        // N-ary operators absorb their limits AND their operand term.
        if let Node::Nary {
            chr,
            mut sub,
            mut sup,
            und_ovr,
            ..
        } = base
        {
            self.consume_scripts(&mut sub, &mut sup)?;
            // Consume operand terms until top-level relation, separator, or delimiter end.
            let body = self.parse_nary_body(stop_cmds)?;
            return Ok(Node::Nary {
                chr,
                sub,
                sup,
                body,
                und_ovr,
            });
        }

        // `\lim_{x \to 0}` → `<m:limLow>`
        if let Node::Run {
            ref text,
            style: TextStyle::Normal,
        } = base
            && matches!(text.as_str(), "lim" | "sup" | "inf" | "max" | "min")
        {
            let mut sub = None;
            let mut sup = None;
            self.consume_scripts(&mut sub, &mut sup)?;
            if sup.is_none()
                && let Some(lim) = sub
            {
                return Ok(Node::LimLow {
                    base: vec![base],
                    lim,
                });
            }
            if sub.is_some() || sup.is_some() {
                return Ok(Node::Script {
                    base: Box::new(base),
                    sub,
                    sup,
                });
            }
            return Ok(base);
        }

        let mut sub = None;
        let mut sup = None;
        self.consume_scripts(&mut sub, &mut sup)?;
        if sub.is_some() || sup.is_some() {
            Ok(Node::Script {
                base: Box::new(base),
                sub,
                sup,
            })
        } else {
            Ok(base)
        }
    }

    fn consume_scripts(
        &mut self,
        sub: &mut Option<Vec<Node>>,
        sup: &mut Option<Vec<Node>>,
    ) -> Result<(), String> {
        loop {
            let save = self.pos;
            self.skip_spaces();
            match self.peek() {
                Some(Token::Underscore) if sub.is_none() => {
                    self.pos += 1;
                    *sub = Some(self.parse_arg_nodes()?);
                }
                Some(Token::Caret) if sup.is_none() => {
                    self.pos += 1;
                    *sup = Some(self.parse_arg_nodes()?);
                }
                Some(Token::Char('\'')) => {
                    self.pos += 1;
                    let mut primes = String::from("′");
                    while matches!(self.peek(), Some(Token::Char('\''))) {
                        primes.push('′');
                        self.pos += 1;
                    }
                    let prime_node = Node::Run {
                        text: primes,
                        style: TextStyle::Math,
                    };
                    match sup {
                        Some(existing) => existing.push(prime_node),
                        None => *sup = Some(vec![prime_node]),
                    }
                }
                _ => {
                    self.pos = save;
                    break;
                }
            }
        }
        Ok(())
    }

    fn parse_nary_body(&mut self, stop_cmds: &[&str]) -> Result<Vec<Node>, String> {
        let mut body = Vec::new();
        while self.pos < self.tokens.len() {
            match self.peek().unwrap() {
                Token::RBrace | Token::Ampersand | Token::Newline => break,
                Token::Cmd(c) if stop_cmds.contains(&c.as_str()) => break,
                Token::Char('=' | '<' | '>' | ',' | ';') => break,
                Token::Cmd(c)
                    if matches!(
                        c.as_str(),
                        "le" | "leq"
                            | "ge"
                            | "geq"
                            | "ne"
                            | "neq"
                            | "approx"
                            | "equiv"
                            | "sim"
                            | "simeq"
                            | "cong"
                            | "to"
                            | "rightarrow"
                            | "Rightarrow"
                            | "implies"
                            | "iff"
                            | "Leftrightarrow"
                            | "quad"
                            | "qquad"
                            | "right"
                            | "end"
                    ) =>
                {
                    break;
                }
                Token::Space => {
                    self.pos += 1;
                }
                _ => {
                    body.push(self.parse_scripted_atom(stop_cmds)?);
                }
            }
        }
        Ok(body)
    }

    fn parse_arg_nodes(&mut self) -> Result<Vec<Node>, String> {
        self.skip_spaces();
        match self.peek() {
            Some(Token::LBrace) => {
                self.pos += 1;
                let nodes = self.parse_seq(&[])?;
                if matches!(self.peek(), Some(Token::RBrace)) {
                    self.pos += 1;
                    Ok(nodes)
                } else {
                    Err("unclosed '{' in math expression".to_string())
                }
            }
            Some(_) => Ok(vec![self.parse_atom(&[])?]),
            None => Err("unexpected end of math expression expecting argument".to_string()),
        }
    }

    fn parse_raw_group_text(&mut self) -> Result<String, String> {
        self.skip_spaces();
        if !matches!(self.peek(), Some(Token::LBrace)) {
            return Err("expected '{...}' text argument".to_string());
        }
        self.pos += 1;
        let mut depth = 1usize;
        let mut text = String::new();
        while self.pos < self.tokens.len() && depth > 0 {
            match &self.tokens[self.pos] {
                Token::LBrace => {
                    depth += 1;
                    self.pos += 1;
                }
                Token::RBrace => {
                    depth -= 1;
                    self.pos += 1;
                }
                Token::Space => {
                    text.push(' ');
                    self.pos += 1;
                }
                Token::Char(c) => {
                    text.push(*c);
                    self.pos += 1;
                }
                Token::LBracket => {
                    text.push('[');
                    self.pos += 1;
                }
                Token::RBracket => {
                    text.push(']');
                    self.pos += 1;
                }
                Token::Ampersand => {
                    text.push('&');
                    self.pos += 1;
                }
                Token::Caret => {
                    text.push('^');
                    self.pos += 1;
                }
                Token::Underscore => {
                    text.push('_');
                    self.pos += 1;
                }
                Token::Cmd(c) => {
                    if let Some(sym) = lookup_symbol(c) {
                        text.push_str(sym);
                    } else if c.len() == 1 {
                        text.push_str(c);
                    } else {
                        text.push('\\');
                        text.push_str(c);
                    }
                    self.pos += 1;
                }
                Token::Newline => {
                    text.push(' ');
                    self.pos += 1;
                }
            }
        }
        if depth != 0 {
            return Err("unclosed '{' in text argument".to_string());
        }
        Ok(text)
    }

    fn parse_optional_bracket(&mut self) -> Result<Option<Vec<Node>>, String> {
        let save = self.pos;
        self.skip_spaces();
        if !matches!(self.peek(), Some(Token::LBracket)) {
            self.pos = save;
            return Ok(None);
        }
        self.pos += 1;
        let mut inner_tokens = Vec::new();
        let mut depth = 0usize;
        while self.pos < self.tokens.len() {
            match &self.tokens[self.pos] {
                Token::LBrace => {
                    depth += 1;
                    inner_tokens.push(self.tokens[self.pos].clone());
                    self.pos += 1;
                }
                Token::RBrace => {
                    depth = depth.saturating_sub(1);
                    inner_tokens.push(self.tokens[self.pos].clone());
                    self.pos += 1;
                }
                Token::RBracket if depth == 0 => {
                    self.pos += 1;
                    let mut sub_parser = Parser::new(&inner_tokens);
                    let nodes = sub_parser.parse_seq(&[])?;
                    return Ok(Some(nodes));
                }
                tok => {
                    inner_tokens.push(tok.clone());
                    self.pos += 1;
                }
            }
        }
        Err("unclosed '[' optional argument".to_string())
    }

    fn parse_delimiter(&mut self) -> Result<String, String> {
        self.skip_spaces();
        match self.peek().cloned() {
            Some(Token::Char('.')) => {
                self.pos += 1;
                Ok(String::new())
            }
            Some(Token::Char(c)) if matches!(c, '(' | ')' | '|' | '/') => {
                self.pos += 1;
                Ok(c.to_string())
            }
            Some(Token::LBracket) => {
                self.pos += 1;
                Ok("[".to_string())
            }
            Some(Token::RBracket) => {
                self.pos += 1;
                Ok("]".to_string())
            }
            Some(Token::Cmd(c)) => {
                self.pos += 1;
                match c.as_str() {
                    "{" => Ok("{".to_string()),
                    "}" => Ok("}".to_string()),
                    "|" | "Vert" => Ok("‖".to_string()),
                    "vert" => Ok("|".to_string()),
                    "langle" => Ok("⟨".to_string()),
                    "rangle" => Ok("⟩".to_string()),
                    "lfloor" => Ok("⌊".to_string()),
                    "rfloor" => Ok("⌋".to_string()),
                    "lceil" => Ok("⌈".to_string()),
                    "rceil" => Ok("⌉".to_string()),
                    other => Err(format!("unsupported delimiter \\{other}")),
                }
            }
            other => Err(format!("expected delimiter, found {other:?}")),
        }
    }

    fn parse_atom(&mut self, stop_cmds: &[&str]) -> Result<Node, String> {
        self.skip_spaces();
        let tok = self
            .peek()
            .cloned()
            .ok_or_else(|| "unexpected end of math expression".to_string())?;
        match tok {
            Token::LBrace => {
                self.pos += 1;
                let nodes = self.parse_seq(&[])?;
                if matches!(self.peek(), Some(Token::RBrace)) {
                    self.pos += 1;
                    Ok(Node::Group(nodes))
                } else {
                    Err("unclosed '{'".to_string())
                }
            }
            Token::LBracket => {
                self.pos += 1;
                Ok(Node::Run {
                    text: "[".to_string(),
                    style: TextStyle::Math,
                })
            }
            Token::RBracket => {
                self.pos += 1;
                Ok(Node::Run {
                    text: "]".to_string(),
                    style: TextStyle::Math,
                })
            }
            Token::Char(c) => {
                self.pos += 1;
                let mapped = match c {
                    '-' => "−".to_string(),
                    other => other.to_string(),
                };
                Ok(Node::Run {
                    text: mapped,
                    style: TextStyle::Math,
                })
            }
            Token::Cmd(name) => {
                self.pos += 1;
                self.parse_command(&name, stop_cmds)
            }
            Token::Ampersand | Token::Newline => {
                self.pos += 1;
                Ok(Node::Run {
                    text: " ".to_string(),
                    style: TextStyle::Normal,
                })
            }
            Token::Caret | Token::Underscore => {
                // Standalone script without base (e.g., `^2`): attach to empty base.
                Ok(Node::Run {
                    text: String::new(),
                    style: TextStyle::Math,
                })
            }
            Token::RBrace | Token::Space => Err(format!("unexpected token {tok:?}")),
        }
    }

    fn parse_command(&mut self, name: &str, _stop_cmds: &[&str]) -> Result<Node, String> {
        match name {
            // Fractions & binomials
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let num = self.parse_arg_nodes()?;
                let den = self.parse_arg_nodes()?;
                Ok(Node::Frac {
                    num,
                    den,
                    no_bar: false,
                })
            }
            "binom" | "dbinom" | "tbinom" => {
                let num = self.parse_arg_nodes()?;
                let den = self.parse_arg_nodes()?;
                Ok(Node::Delim {
                    beg: "(".to_string(),
                    end: ")".to_string(),
                    body: vec![Node::Frac {
                        num,
                        den,
                        no_bar: true,
                    }],
                })
            }
            // Radicals
            "sqrt" => {
                let deg = self.parse_optional_bracket()?;
                let body = self.parse_arg_nodes()?;
                Ok(Node::Rad { deg, body })
            }
            // Delimiters
            "left" => {
                let beg = self.parse_delimiter()?;
                let body = self.parse_seq(&["right"])?;
                if matches!(self.peek(), Some(Token::Cmd(c)) if c == "right") {
                    self.pos += 1;
                    let end = self.parse_delimiter()?;
                    Ok(Node::Delim { beg, end, body })
                } else {
                    Err("missing \\right for \\left".to_string())
                }
            }
            "big" | "Big" | "bigg" | "Bigg" | "bigl" | "bigr" | "Bigl" | "Bigr" | "biggl"
            | "biggr" | "Biggl" | "Biggr" => {
                let d = self.parse_delimiter()?;
                Ok(Node::Run {
                    text: d,
                    style: TextStyle::Math,
                })
            }
            // Environments
            "begin" => {
                let env = self.parse_raw_group_text()?;
                self.parse_environment(env.trim())
            }
            // N-ary operators
            "int" => Ok(Node::Nary {
                chr: "∫".to_string(),
                sub: None,
                sup: None,
                body: Vec::new(),
                und_ovr: false,
            }),
            "iint" => Ok(Node::Nary {
                chr: "∬".to_string(),
                sub: None,
                sup: None,
                body: Vec::new(),
                und_ovr: false,
            }),
            "iiint" => Ok(Node::Nary {
                chr: "∭".to_string(),
                sub: None,
                sup: None,
                body: Vec::new(),
                und_ovr: false,
            }),
            "oint" => Ok(Node::Nary {
                chr: "∮".to_string(),
                sub: None,
                sup: None,
                body: Vec::new(),
                und_ovr: false,
            }),
            "sum" => Ok(Node::Nary {
                chr: "∑".to_string(),
                sub: None,
                sup: None,
                body: Vec::new(),
                und_ovr: true,
            }),
            "prod" => Ok(Node::Nary {
                chr: "∏".to_string(),
                sub: None,
                sup: None,
                body: Vec::new(),
                und_ovr: true,
            }),
            "coprod" => Ok(Node::Nary {
                chr: "∐".to_string(),
                sub: None,
                sup: None,
                body: Vec::new(),
                und_ovr: true,
            }),
            "bigcup" => Ok(Node::Nary {
                chr: "⋃".to_string(),
                sub: None,
                sup: None,
                body: Vec::new(),
                und_ovr: true,
            }),
            "bigcap" => Ok(Node::Nary {
                chr: "⋂".to_string(),
                sub: None,
                sup: None,
                body: Vec::new(),
                und_ovr: true,
            }),
            "bigvee" => Ok(Node::Nary {
                chr: "⋁".to_string(),
                sub: None,
                sup: None,
                body: Vec::new(),
                und_ovr: true,
            }),
            "bigwedge" => Ok(Node::Nary {
                chr: "⋀".to_string(),
                sub: None,
                sup: None,
                body: Vec::new(),
                und_ovr: true,
            }),
            "bigoplus" => Ok(Node::Nary {
                chr: "⨁".to_string(),
                sub: None,
                sup: None,
                body: Vec::new(),
                und_ovr: true,
            }),
            "bigotimes" => Ok(Node::Nary {
                chr: "⨂".to_string(),
                sub: None,
                sup: None,
                body: Vec::new(),
                und_ovr: true,
            }),
            // Accents & bars
            "hat" | "widehat" => Ok(Node::Accent {
                chr: "\u{0302}".to_string(),
                body: self.parse_arg_nodes()?,
            }),
            "bar" => Ok(Node::Accent {
                chr: "\u{0304}".to_string(),
                body: self.parse_arg_nodes()?,
            }),
            "vec" => Ok(Node::Accent {
                chr: "\u{20D7}".to_string(),
                body: self.parse_arg_nodes()?,
            }),
            "tilde" | "widetilde" => Ok(Node::Accent {
                chr: "\u{0303}".to_string(),
                body: self.parse_arg_nodes()?,
            }),
            "dot" => Ok(Node::Accent {
                chr: "\u{0307}".to_string(),
                body: self.parse_arg_nodes()?,
            }),
            "ddot" => Ok(Node::Accent {
                chr: "\u{0308}".to_string(),
                body: self.parse_arg_nodes()?,
            }),
            "check" => Ok(Node::Accent {
                chr: "\u{030C}".to_string(),
                body: self.parse_arg_nodes()?,
            }),
            "breve" => Ok(Node::Accent {
                chr: "\u{0306}".to_string(),
                body: self.parse_arg_nodes()?,
            }),
            "acute" => Ok(Node::Accent {
                chr: "\u{0301}".to_string(),
                body: self.parse_arg_nodes()?,
            }),
            "grave" => Ok(Node::Accent {
                chr: "\u{0300}".to_string(),
                body: self.parse_arg_nodes()?,
            }),
            "overline" => Ok(Node::Bar {
                top: true,
                body: self.parse_arg_nodes()?,
            }),
            "underline" => Ok(Node::Bar {
                top: false,
                body: self.parse_arg_nodes()?,
            }),
            // Text & font styles
            "text" | "textrm" | "mbox" | "hbox" | "textnormal" | "textup" | "textmd" => {
                let text = self.parse_raw_group_text()?;
                Ok(Node::Run {
                    text,
                    style: TextStyle::Normal,
                })
            }
            "operatorname" => {
                // Support `\operatorname*{...}` by consuming optional `*`.
                self.skip_spaces();
                if matches!(self.peek(), Some(Token::Char('*'))) {
                    self.pos += 1;
                }
                let text = self.parse_raw_group_text()?;
                Ok(Node::Run {
                    text,
                    style: TextStyle::Normal,
                })
            }
            "mathrm" => {
                let text = self.parse_raw_group_text()?;
                Ok(Node::Run {
                    text,
                    style: TextStyle::Normal,
                })
            }
            "mathbf" | "boldsymbol" | "bm" | "textbf" => {
                let nodes = self.parse_arg_nodes()?;
                Ok(Node::Group(restyle_nodes(nodes, TextStyle::Bold)))
            }
            "mathit" | "textit" => {
                let nodes = self.parse_arg_nodes()?;
                Ok(Node::Group(restyle_nodes(nodes, TextStyle::Italic)))
            }
            "mathsf" => {
                let nodes = self.parse_arg_nodes()?;
                Ok(Node::Group(restyle_nodes(nodes, TextStyle::SansSerif)))
            }
            "mathtt" => {
                let nodes = self.parse_arg_nodes()?;
                Ok(Node::Group(restyle_nodes(nodes, TextStyle::Monospace)))
            }
            "mathbb" => {
                let nodes = self.parse_arg_nodes()?;
                Ok(Node::Group(restyle_nodes(nodes, TextStyle::DoubleStruck)))
            }
            "mathcal" | "mathscr" => {
                let nodes = self.parse_arg_nodes()?;
                Ok(Node::Group(restyle_nodes(nodes, TextStyle::Script)))
            }
            "mathfrak" => {
                let nodes = self.parse_arg_nodes()?;
                Ok(Node::Group(restyle_nodes(nodes, TextStyle::Fraktur)))
            }
            "pmod" => {
                let inner = self.parse_arg_nodes()?;
                let mut body = vec![Node::Run {
                    text: "mod ".to_string(),
                    style: TextStyle::Normal,
                }];
                body.extend(inner);
                Ok(Node::Group(vec![
                    Node::Run {
                        text: " ".to_string(),
                        style: TextStyle::Normal,
                    },
                    Node::Delim {
                        beg: "(".to_string(),
                        end: ")".to_string(),
                        body,
                    },
                ]))
            }
            "bmod" => Ok(Node::Run {
                text: " mod ".to_string(),
                style: TextStyle::Normal,
            }),
            // Spacing commands
            "," | ":" | ";" => Ok(Node::Run {
                text: "\u{2009}".to_string(),
                style: TextStyle::Normal,
            }),
            " " => Ok(Node::Run {
                text: " ".to_string(),
                style: TextStyle::Normal,
            }),
            "!" => Ok(Node::Run {
                text: String::new(),
                style: TextStyle::Normal,
            }),
            "quad" => Ok(Node::Run {
                text: "\u{2001}".to_string(),
                style: TextStyle::Normal,
            }),
            "qquad" => Ok(Node::Run {
                text: "\u{2001}\u{2001}".to_string(),
                style: TextStyle::Normal,
            }),
            // Sizing / style hints that can be ignored cleanly in OMML
            "displaystyle" | "textstyle" | "scriptstyle" | "scriptscriptstyle" | "limits"
            | "nolimits" => Ok(Node::Run {
                text: String::new(),
                style: TextStyle::Math,
            }),
            // Named Roman functions
            "sin" | "cos" | "tan" | "cot" | "sec" | "csc" | "arcsin" | "arccos" | "arctan"
            | "sinh" | "cosh" | "tanh" | "coth" | "log" | "ln" | "lg" | "exp" | "lim" | "sup"
            | "inf" | "max" | "min" | "det" | "dim" | "ker" | "deg" | "gcd" | "arg" | "Pr"
            | "hom" | "mod" => Ok(Node::Run {
                text: name.to_string(),
                style: TextStyle::Normal,
            }),
            "argmin" => Ok(Node::Run {
                text: "arg min".to_string(),
                style: TextStyle::Normal,
            }),
            "argmax" => Ok(Node::Run {
                text: "arg max".to_string(),
                style: TextStyle::Normal,
            }),
            "limsup" => Ok(Node::Run {
                text: "lim sup".to_string(),
                style: TextStyle::Normal,
            }),
            "liminf" => Ok(Node::Run {
                text: "lim inf".to_string(),
                style: TextStyle::Normal,
            }),
            // Escaped literal punctuation
            "{" | "}" | "%" | "_" | "$" | "&" | "#" => Ok(Node::Run {
                text: name.to_string(),
                style: TextStyle::Math,
            }),
            other => {
                if let Some(sym) = lookup_symbol(other) {
                    Ok(Node::Run {
                        text: sym.to_string(),
                        style: TextStyle::Math,
                    })
                } else {
                    Err(format!("unsupported LaTeX macro for OMML: \\{other}"))
                }
            }
        }
    }

    fn parse_environment(&mut self, env: &str) -> Result<Node, String> {
        // Consume column spec / alignment count argument on `array`, `subarray`, `alignedat`.
        if matches!(env, "array" | "subarray" | "alignedat") {
            let _ = self.parse_raw_group_text();
        }
        let matrix_delims = match env {
            "pmatrix" => Some((Some("(".to_string()), Some(")".to_string()))),
            "bmatrix" => Some((Some("[".to_string()), Some("]".to_string()))),
            "Bmatrix" => Some((Some("{".to_string()), Some("}".to_string()))),
            "vmatrix" => Some((Some("|".to_string()), Some("|".to_string()))),
            "Vmatrix" => Some((Some("‖".to_string()), Some("‖".to_string()))),
            "matrix" | "smallmatrix" | "array" | "subarray" => Some((None, None)),
            "cases" | "dcases" => Some((Some("{".to_string()), Some(String::new()))),
            "rcases" => Some((Some(String::new()), Some("}".to_string()))),
            "aligned" | "alignedat" | "align" | "align*" | "gathered" | "gather" | "gather*"
            | "split" => None,
            other => return Err(format!("unsupported LaTeX environment for OMML: {other}")),
        };

        let mut rows: Vec<Vec<Vec<Node>>> = Vec::new();
        let mut current_row: Vec<Vec<Node>> = Vec::new();

        loop {
            let cell = self.parse_seq(&["end"])?;
            current_row.push(cell);
            match self.peek() {
                Some(Token::Ampersand) => {
                    self.pos += 1;
                }
                Some(Token::Newline) => {
                    self.pos += 1;
                    // Optional `[spacing]` after `\\`
                    let _ = self.parse_optional_bracket();
                    rows.push(std::mem::take(&mut current_row));
                }
                Some(Token::Cmd(c)) if c == "end" => {
                    self.pos += 1;
                    let end_env = self.parse_raw_group_text()?;
                    if end_env.trim() != env {
                        return Err(format!("mismatched \\end{{{end_env}}} for \\begin{{{env}}}"));
                    }
                    if !current_row.is_empty()
                        && !(current_row.len() == 1 && current_row[0].is_empty() && !rows.is_empty())
                    {
                        rows.push(current_row);
                    }
                    break;
                }
                _ => {
                    return Err(format!("unclosed environment \\begin{{{env}}}"));
                }
            }
        }

        if let Some((beg, end)) = matrix_delims {
            // Normalize row column counts to max columns (required by OMML `<m:m>`).
            let max_cols = rows.iter().map(|r| r.len()).max().unwrap_or(1).max(1);
            for row in &mut rows {
                while row.len() < max_cols {
                    row.push(Vec::new());
                }
            }
            Ok(Node::Matrix { rows, beg, end })
        } else {
            // Equation array (`aligned`, `gathered`, etc.): flatten `&` columns into equation rows.
            let eq_rows: Vec<Vec<Node>> = rows
                .into_iter()
                .map(|cells| {
                    let mut line = Vec::new();
                    for (idx, cell) in cells.into_iter().enumerate() {
                        if idx > 0 {
                            line.push(Node::Run {
                                text: " ".to_string(),
                                style: TextStyle::Normal,
                            });
                        }
                        line.extend(cell);
                    }
                    line
                })
                .collect();
            Ok(Node::EqArr { rows: eq_rows })
        }
    }
}

fn restyle_nodes(nodes: Vec<Node>, style: TextStyle) -> Vec<Node> {
    nodes
        .into_iter()
        .map(|n| match n {
            Node::Run { text, .. } => Node::Run { text, style },
            Node::Group(inner) => Node::Group(restyle_nodes(inner, style)),
            other => other,
        })
        .collect()
}

fn lookup_symbol(name: &str) -> Option<&'static str> {
    Some(match name {
        // Greek lowercase
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" => "ϵ",
        "varepsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "vartheta" => "ϑ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" => "π",
        "varpi" => "ϖ",
        "rho" => "ρ",
        "varrho" => "ϱ",
        "sigma" => "σ",
        "varsigma" => "ς",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" => "ϕ",
        "varphi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        // Greek uppercase
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Upsilon" => "Υ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        // Operators & relations
        "pm" => "±",
        "mp" => "∓",
        "times" => "×",
        "div" => "÷",
        "cdot" => "⋅",
        "ast" => "∗",
        "star" => "⋆",
        "circ" => "∘",
        "bullet" => "•",
        "oplus" => "⊕",
        "ominus" => "⊖",
        "otimes" => "⊗",
        "oslash" => "⊘",
        "odot" => "⊙",
        "le" | "leq" => "≤",
        "ge" | "geq" => "≥",
        "ne" | "neq" => "≠",
        "approx" => "≈",
        "equiv" => "≡",
        "sim" => "∼",
        "simeq" => "≃",
        "cong" => "≅",
        "propto" => "∝",
        "ll" => "≪",
        "gg" => "≫",
        "prec" => "≺",
        "succ" => "≻",
        "preceq" => "⪯",
        "succeq" => "⪰",
        // Set theory & logic
        "in" => "∈",
        "notin" => "∉",
        "ni" => "∋",
        "subset" => "⊂",
        "supset" => "⊃",
        "subseteq" => "⊆",
        "supseteq" => "⊇",
        "cup" => "∪",
        "cap" => "∩",
        "setminus" => "∖",
        "emptyset" | "varnothing" => "∅",
        "forall" => "∀",
        "exists" => "∃",
        "nexists" => "∄",
        "neg" | "lnot" => "¬",
        "land" | "wedge" => "∧",
        "lor" | "vee" => "∨",
        "top" => "⊤",
        "bot" => "⊥",
        "vdash" => "⊢",
        "models" => "⊨",
        // Arrows
        "to" | "rightarrow" => "→",
        "leftarrow" | "gets" => "←",
        "leftrightarrow" => "↔",
        "Rightarrow" | "implies" => "⇒",
        "Leftarrow" => "⇐",
        "Leftrightarrow" | "iff" => "⇔",
        "mapsto" => "↦",
        "longrightarrow" => "⟶",
        "longleftarrow" => "⟵",
        "longleftrightarrow" => "⟷",
        "Longrightarrow" => "⟹",
        "Longleftarrow" => "⟸",
        "Longleftrightarrow" => "⟺",
        "uparrow" => "↑",
        "downarrow" => "↓",
        "updownarrow" => "↕",
        // Calculus & miscellaneous
        "infty" => "∞",
        "partial" => "∂",
        "nabla" => "∇",
        "dots" | "ldots" => "…",
        "cdots" => "⋯",
        "vdots" => "⋮",
        "ddots" => "⋱",
        "aleph" => "ℵ",
        "hbar" => "ℏ",
        "ell" => "ℓ",
        "Re" => "ℜ",
        "Im" => "ℑ",
        "wp" => "℘",
        "angle" => "∠",
        "perp" => "⊥",
        "parallel" => "∥",
        "triangle" => "△",
        "square" => "□",
        "degree" => "°",
        "prime" => "′",
        "vert" => "|",
        "Vert" | "|" => "‖",
        "langle" => "⟨",
        "rangle" => "⟩",
        "lfloor" => "⌊",
        "rfloor" => "⌋",
        "lceil" => "⌈",
        "rceil" => "⌉",
        "backslash" => "\\",
        "mid" => "∣",
        "colon" => ":",
        _ => return None,
    })
}

// ── OMML XML Emitter ─────────────────────────────────────────────────────────

fn emit_nodes(nodes: &[Node], display: bool, out: &mut String) {
    for node in nodes {
        emit_node(node, display, out);
    }
}

fn emit_run(text: &str, style: TextStyle, out: &mut String) {
    if text.is_empty() {
        return;
    }
    let escaped = escape_xml(text);
    let m_rpr = match style {
        TextStyle::Math => "",
        TextStyle::Normal => "<m:rPr><m:nor/></m:rPr>",
        TextStyle::Bold => "<m:rPr><m:sty m:val=\"b\"/></m:rPr>",
        TextStyle::Italic => "<m:rPr><m:sty m:val=\"i\"/></m:rPr>",
        TextStyle::SansSerif => "<m:rPr><m:scr m:val=\"sans-serif\"/><m:sty m:val=\"p\"/></m:rPr>",
        TextStyle::Monospace => "<m:rPr><m:scr m:val=\"monospace\"/><m:sty m:val=\"p\"/></m:rPr>",
        TextStyle::DoubleStruck => {
            "<m:rPr><m:scr m:val=\"double-struck\"/><m:sty m:val=\"p\"/></m:rPr>"
        }
        TextStyle::Script => "<m:rPr><m:scr m:val=\"script\"/><m:sty m:val=\"p\"/></m:rPr>",
        TextStyle::Fraktur => "<m:rPr><m:scr m:val=\"fraktur\"/><m:sty m:val=\"p\"/></m:rPr>",
    };
    out.push_str("<m:r>");
    out.push_str(m_rpr);
    out.push_str(
        "<w:rPr><w:rFonts w:ascii=\"Cambria Math\" w:hAnsi=\"Cambria Math\"/></w:rPr><m:t xml:space=\"preserve\">",
    );
    out.push_str(&escaped);
    out.push_str("</m:t></m:r>");
}

fn emit_node(node: &Node, display: bool, out: &mut String) {
    match node {
        Node::Run { text, style } => emit_run(text, *style, out),
        Node::Group(inner) => emit_nodes(inner, display, out),
        Node::Frac { num, den, no_bar } => {
            out.push_str("<m:f>");
            if *no_bar {
                out.push_str("<m:fPr><m:type m:val=\"noBar\"/></m:fPr>");
            }
            out.push_str("<m:num>");
            emit_nodes(num, false, out);
            out.push_str("</m:num><m:den>");
            emit_nodes(den, false, out);
            out.push_str("</m:den></m:f>");
        }
        Node::Rad { deg, body } => {
            out.push_str("<m:rad>");
            if let Some(d) = deg {
                out.push_str("<m:deg>");
                emit_nodes(d, false, out);
                out.push_str("</m:deg>");
            } else {
                out.push_str("<m:radPr><m:degHide m:val=\"1\"/></m:radPr><m:deg/>");
            }
            out.push_str("<m:e>");
            emit_nodes(body, false, out);
            out.push_str("</m:e></m:rad>");
        }
        Node::Script { base, sub, sup } => match (sub, sup) {
            (Some(s), Some(p)) => {
                out.push_str("<m:sSubSup><m:e>");
                emit_node(base, false, out);
                out.push_str("</m:e><m:sub>");
                emit_nodes(s, false, out);
                out.push_str("</m:sub><m:sup>");
                emit_nodes(p, false, out);
                out.push_str("</m:sup></m:sSubSup>");
            }
            (Some(s), None) => {
                out.push_str("<m:sSub><m:e>");
                emit_node(base, false, out);
                out.push_str("</m:e><m:sub>");
                emit_nodes(s, false, out);
                out.push_str("</m:sub></m:sSub>");
            }
            (None, Some(p)) => {
                out.push_str("<m:sSup><m:e>");
                emit_node(base, false, out);
                out.push_str("</m:e><m:sup>");
                emit_nodes(p, false, out);
                out.push_str("</m:sup></m:sSup>");
            }
            (None, None) => emit_node(base, display, out),
        },
        Node::Nary {
            chr,
            sub,
            sup,
            body,
            und_ovr,
        } => {
            let lim_loc = if *und_ovr && display {
                "undOvr"
            } else {
                "subSup"
            };
            let sub_hide = if sub.is_some() { "0" } else { "1" };
            let sup_hide = if sup.is_some() { "0" } else { "1" };
            out.push_str(&format!(
                "<m:nary><m:naryPr><m:chr m:val=\"{}\"/><m:limLoc m:val=\"{lim_loc}\"/><m:subHide m:val=\"{sub_hide}\"/><m:supHide m:val=\"{sup_hide}\"/></m:naryPr>",
                escape_xml(chr)
            ));
            out.push_str("<m:sub>");
            if let Some(s) = sub {
                emit_nodes(s, false, out);
            }
            out.push_str("</m:sub><m:sup>");
            if let Some(p) = sup {
                emit_nodes(p, false, out);
            }
            out.push_str("</m:sup><m:e>");
            emit_nodes(body, display, out);
            out.push_str("</m:e></m:nary>");
        }
        Node::LimLow { base, lim } => {
            out.push_str("<m:limLow><m:e>");
            emit_nodes(base, false, out);
            out.push_str("</m:e><m:lim>");
            emit_nodes(lim, false, out);
            out.push_str("</m:lim></m:limLow>");
        }
        Node::Delim { beg, end, body } => {
            out.push_str(&format!(
                "<m:d><m:dPr><m:begChr m:val=\"{}\"/><m:endChr m:val=\"{}\"/></m:dPr><m:e>",
                escape_xml(beg),
                escape_xml(end)
            ));
            emit_nodes(body, display, out);
            out.push_str("</m:e></m:d>");
        }
        Node::Matrix { rows, beg, end } => {
            let has_delim = beg.is_some() || end.is_some();
            if has_delim {
                let b = beg.as_deref().unwrap_or("");
                let e = end.as_deref().unwrap_or("");
                out.push_str(&format!(
                    "<m:d><m:dPr><m:begChr m:val=\"{}\"/><m:endChr m:val=\"{}\"/></m:dPr><m:e>",
                    escape_xml(b),
                    escape_xml(e)
                ));
            }
            out.push_str("<m:m>");
            for row in rows {
                out.push_str("<m:mr>");
                for cell in row {
                    out.push_str("<m:e>");
                    emit_nodes(cell, false, out);
                    out.push_str("</m:e>");
                }
                out.push_str("</m:mr>");
            }
            out.push_str("</m:m>");
            if has_delim {
                out.push_str("</m:e></m:d>");
            }
        }
        Node::EqArr { rows } => {
            out.push_str("<m:eqArr>");
            for row in rows {
                out.push_str("<m:e>");
                emit_nodes(row, display, out);
                out.push_str("</m:e>");
            }
            out.push_str("</m:eqArr>");
        }
        Node::Accent { chr, body } => {
            out.push_str(&format!(
                "<m:acc><m:accPr><m:chr m:val=\"{}\"/></m:accPr><m:e>",
                escape_xml(chr)
            ));
            emit_nodes(body, false, out);
            out.push_str("</m:e></m:acc>");
        }
        Node::Bar { top, body } => {
            let pos = if *top { "top" } else { "bot" };
            out.push_str(&format!(
                "<m:bar><m:barPr><m:pos m:val=\"{pos}\"/></m:barPr><m:e>"
            ));
            emit_nodes(body, false, out);
            out.push_str("</m:e></m:bar>");
        }
    }
}
