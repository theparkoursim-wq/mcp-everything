//! The steps of a tool: `let book = Workbooks.Open({path}, ReadOnly:=true)`.
//!
//! A step is read once, before anything runs. A value from the AI goes into a finished step, as a
//! value. It is never pasted into text that is read afterwards, so it can't become part of the step.

#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    /// `{path}`: what the AI gave. `{table.rows}` and `{table.columns}` are the size of a table.
    Given(String),
    Text(String),
    Number(f64),
    Bool(bool),
    /// Nothing between two commas.
    Skipped,
    /// A name from an earlier `let`, or a constant of the program such as `xlTypePDF`.
    Name(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub name: String,
    pub args: Vec<(Option<String>, Arg)>,
    /// `[]`: do the rest for each item.
    pub each: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub keep: Option<String>,
    pub links: Vec<Link>,
    pub set: Option<Arg>,
}

struct Reader<'a> {
    all: &'a str,
    at: usize,
}

type Read<T> = Result<T, String>;

impl Reader<'_> {
    fn rest(&self) -> &str {
        &self.all[self.at..]
    }

    fn skip(&mut self) {
        self.at += self.rest().len() - self.rest().trim_start().len();
    }

    fn eat(&mut self, what: &str) -> bool {
        self.skip();
        let found = self.rest().starts_with(what);
        if found {
            self.at += what.len();
        }
        found
    }

    fn wrong<T>(&self, wanted: &str) -> Read<T> {
        let rest = self.rest().trim();
        let rest = if rest.is_empty() {
            "the end".into()
        } else {
            format!("`{rest}`")
        };
        Err(format!("in `{}`: expected {wanted} at {rest}", self.all))
    }

    fn name(&mut self) -> Read<String> {
        self.skip();
        let end = self
            .rest()
            .find(|c: char| !c.is_alphanumeric() && c != '_')
            .unwrap_or(self.rest().len());
        if end == 0 || self.rest().starts_with(|c: char| c.is_ascii_digit()) {
            return self.wrong("a name");
        }
        let name = self.rest()[..end].to_string();
        self.at += end;
        Ok(name)
    }

    fn arg(&mut self) -> Read<Arg> {
        self.skip();
        match self.rest().chars().next() {
            Some('{') => {
                self.at += 1;
                let mut name = self.name()?;
                if self.eat(".") {
                    match self.name()?.as_str() {
                        part @ ("rows" | "columns") => name = format!("{name}.{part}"),
                        _ => {
                            return self
                                .wrong("`rows` or `columns` before it, not something else,");
                        }
                    }
                }
                if self.eat("}") {
                    Ok(Arg::Given(name))
                } else {
                    self.wrong("`}`")
                }
            }
            Some(quote @ ('\'' | '"')) => {
                self.at += 1;
                let Some(end) = self.rest().find(quote) else {
                    return self.wrong("a closing quote");
                };
                let text = self.rest()[..end].to_string();
                self.at += end + 1;
                Ok(Arg::Text(text))
            }
            Some(c) if c.is_ascii_digit() || c == '-' => {
                let end = self.rest()[1..]
                    .find(|c: char| !c.is_ascii_digit() && c != '.')
                    .map_or(self.rest().len(), |i| i + 1);
                let Ok(n) = self.rest()[..end].parse() else {
                    return self.wrong("a number");
                };
                self.at += end;
                Ok(Arg::Number(n))
            }
            Some(',' | ')') => Ok(Arg::Skipped),
            _ => Ok(match self.name()?.as_str() {
                "true" => Arg::Bool(true),
                "false" => Arg::Bool(false),
                name => Arg::Name(name.into()),
            }),
        }
    }

    fn args(&mut self) -> Read<Vec<(Option<String>, Arg)>> {
        let mut args = Vec::new();
        if self.eat(")") {
            return Ok(args);
        }
        loop {
            let start = self.at;
            let named = self.name().ok().filter(|_| self.eat(":="));
            if named.is_none() {
                self.at = start;
                if args
                    .last()
                    .is_some_and(|(n, _): &(Option<String>, Arg)| n.is_some())
                {
                    return self.wrong("`Name:=`, because the one before has a name,");
                }
            }
            args.push((named, self.arg()?));
            if self.eat(")") {
                return Ok(args);
            }
            if !self.eat(",") {
                return self.wrong("`,` or `)`");
            }
        }
    }
}

impl std::str::FromStr for Step {
    type Err = String;

    fn from_str(all: &str) -> Read<Self> {
        let mut r = Reader { all, at: 0 };
        let keep = if r.eat("let ") {
            let name = r.name()?;
            if !r.eat("=") {
                return r.wrong("`=`");
            }
            Some(name)
        } else {
            None
        };
        let mut links = Vec::new();
        loop {
            let name = r.name()?;
            let args = if r.eat("(") { r.args()? } else { Vec::new() };
            let each = r.eat("[]");
            links.push(Link { name, args, each });
            if !r.eat(".") {
                break;
            }
        }
        let set = if r.eat("=") {
            if keep.is_some() {
                return r.wrong("one `=`");
            }
            Some(r.arg()?)
        } else {
            None
        };
        r.skip();
        if !r.rest().is_empty() {
            return r.wrong("`.`, `=` or the end");
        }
        if set.is_some() && links.iter().any(|l| l.each) {
            return Err(format!(
                "in `{all}`: `[]` reads many things, so it can't be set"
            ));
        }
        Ok(Self { keep, links, set })
    }
}

impl Step {
    pub fn all_args(&self) -> impl Iterator<Item = &Arg> {
        self.links
            .iter()
            .flat_map(|l| l.args.iter().map(|a| &a.1))
            .chain(&self.set)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(s: &str) -> Step {
        s.parse().unwrap()
    }

    #[test]
    fn reads_steps() {
        let s = read("let book = Workbooks.Open({path}, , true, Password:='a, b')");
        assert_eq!(s.keep.as_deref(), Some("book"));
        assert_eq!(
            s.links[1].args,
            [
                (None, Arg::Given("path".into())),
                (None, Arg::Skipped),
                (None, Arg::Bool(true)),
                (Some("Password".into()), Arg::Text("a, b".into()))
            ]
        );
        let s = read("book.Worksheets[].Name");
        assert!(s.links[1].each && s.links.len() == 3);
        let s = read("sheet.Range('A1').Value = -2.5");
        assert_eq!(s.set, Some(Arg::Number(-2.5)));
        assert_eq!(
            read("Resize({t.rows}, {t.columns})").links[0].args[1].1,
            Arg::Given("t.columns".into())
        );
        assert_eq!(read("Quit()").links[0].args, []);
        assert_eq!(
            read("Close(SaveChanges:=xlNo)").links[0].args[0].1,
            Arg::Name("xlNo".into())
        );
    }

    #[test]
    fn refuses_what_it_does_not_know() {
        for bad in [
            "",
            "a.",
            "a(",
            "a('x)",
            "a(1 2)",
            "a = ",
            "let x",
            "let x = a = 1",
            "a; b",
            "a(b(c))",
            "a[].b = 1",
            "a(X:=1, 2)",
            "a({p)",
            "1a",
            "a + b",
            "a({x.y})",
        ] {
            assert!(bad.parse::<Step>().is_err(), "{bad}");
        }
    }
}
