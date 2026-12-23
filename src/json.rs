//! Just enough JSON to read what his own sites answer.

use std::iter::Peekable;
use std::str::Chars;

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    List(Vec<Json>),
    /// In the order written.
    Map(Vec<(String, Json)>),
}

impl Json {
    pub fn read(s: &str) -> Option<Json> {
        let mut c = s.chars().peekable();
        let v = value(&mut c, 0)?;
        blank(&mut c);
        c.next().is_none().then_some(v)
    }
    pub fn get(&self, k: &str) -> Option<&Json> {
        self.pairs().iter().find(|p| p.0 == k).map(|p| &p.1)
    }
    pub fn pairs(&self) -> &[(String, Json)] {
        if let Json::Map(m) = self { m } else { &[] }
    }
    pub fn str(&self, k: &str) -> &str {
        if let Some(Json::Str(s)) = self.get(k) { s } else { "" }
    }
    pub fn num(&self, k: &str) -> Option<f32> {
        if let Some(Json::Num(n)) = self.get(k) { Some(*n as f32) } else { None }
    }
}

fn blank(c: &mut Peekable<Chars>) {
    while c.next_if(|x| x.is_ascii_whitespace()).is_some() {}
}

fn value(c: &mut Peekable<Chars>, deep: u8) -> Option<Json> {
    if deep > 60 {
        return None;
    }
    blank(c);
    match *c.peek()? {
        '"' => text(c).map(Json::Str),
        open @ ('[' | '{') => {
            c.next();
            let close = if open == '[' { ']' } else { '}' };
            let (mut list, mut map) = (vec![], vec![]);
            blank(c);
            if c.next_if_eq(&close).is_none() {
                loop {
                    if open == '{' {
                        blank(c);
                        let k = text(c)?;
                        blank(c);
                        c.next_if_eq(&':')?;
                        map.push((k, value(c, deep + 1)?));
                    } else {
                        list.push(value(c, deep + 1)?);
                    }
                    blank(c);
                    match c.next()? {
                        ',' => {}
                        x if x == close => break,
                        _ => return None,
                    }
                }
            }
            Some(if open == '[' { Json::List(list) } else { Json::Map(map) })
        }
        _ => {
            let mut w = String::new();
            while let Some(x) = c.next_if(|x| x.is_ascii_alphanumeric() || "+-.".contains(*x)) {
                w.push(x);
            }
            match w.as_str() {
                "null" => Some(Json::Null),
                "true" => Some(Json::Bool(true)),
                "false" => Some(Json::Bool(false)),
                n => n.parse().ok().map(Json::Num),
            }
        }
    }
}

fn text(c: &mut Peekable<Chars>) -> Option<String> {
    c.next_if_eq(&'"')?;
    let hex = |c: &mut Peekable<Chars>| u32::from_str_radix(&(0..4).filter_map(|_| c.next()).collect::<String>(), 16).ok();
    let mut s = String::new();
    loop {
        match c.next()? {
            '"' => return Some(s),
            '\\' => match c.next()? {
                'n' => s.push('\n'),
                't' => s.push('\t'),
                'r' | 'b' | 'f' => {}
                'u' => {
                    let mut u = hex(c)?;
                    if (0xD800..0xDC00).contains(&u) && c.next_if_eq(&'\\').is_some() {
                        c.next();
                        u = 0x10000 + ((u - 0xD800) << 10) + hex(c)?.wrapping_sub(0xDC00) % 0x400;
                    }
                    s.push(char::from_u32(u).unwrap_or('\u{FFFD}'));
                }
                x => s.push(x),
            },
            x => s.push(x),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Json;

    #[test]
    fn reads() {
        let j = Json::read(r#" {"a":[1,-2.5e1,{}],"b":"x\u00d7\/\ud83d\ude00","c":null, "d":true} "#).unwrap();
        assert_eq!((j.str("b"), j.get("a").unwrap()), ("x\u{d7}/\u{1f600}", &Json::List(vec![Json::Num(1.0), Json::Num(-25.0), Json::Map(vec![])])));
        assert!(Json::read("{\"a\":1").is_none() && Json::read("[1,]").is_none() && Json::read("1 2").is_none());
    }
}
