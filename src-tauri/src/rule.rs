//! Rules: small formulas that move a layer of a scene, such as `0.02 * sin(t)`.
//!
//! A rule is read once, when its scene is opened, and worked out for every drawing. It can use numbers,
//! `+ - * /`, brackets, `sin cos abs min max`, and these names: `t` (seconds), `mouse_x` and `mouse_y`
//! (where the mouse is, from -1 to 1), `beat` (the music's beat, from 0 to 1) and `pi`. The editor
//! reads rules the same way, in `src/editor.js`.

/// What a rule can ask for at the moment of a drawing.
#[derive(Clone, Copy, Default)]
pub struct Values {
    pub t: f32,
    pub mouse_x: f32,
    pub mouse_y: f32,
    pub beat: f32,
}

enum Part {
    Number(f32),
    T,
    MouseX,
    MouseY,
    Beat,
    Minus(Box<Part>),
    Two(char, Box<Part>, Box<Part>),
    Call(&'static str, Vec<Part>),
}

pub struct Rule {
    part: Part,
    /// Whether it asks where the mouse is, or for the beat. Those are only looked up when some rule wants them.
    pub mouse: bool,
    pub beat: bool,
}

/// The functions, each with how many numbers it takes.
const CALLS: [(&str, usize); 5] = [("sin", 1), ("cos", 1), ("abs", 1), ("min", 2), ("max", 2)];

struct Reader<'a> {
    text: &'a [u8],
    at: usize,
    mouse: bool,
    beat: bool,
}

impl Reader<'_> {
    fn next(&mut self) -> Option<u8> {
        while self.text.get(self.at).is_some_and(|c| c.is_ascii_whitespace()) {
            self.at += 1;
        }
        self.text.get(self.at).copied()
    }

    fn take(&mut self, sign: u8) -> bool {
        let found = self.next() == Some(sign);
        self.at += usize::from(found);
        found
    }

    /// Sums: `a + b - c`.
    fn sum(&mut self) -> Option<Part> {
        let mut part = self.product()?;
        loop {
            let sign = if self.take(b'+') { '+' } else if self.take(b'-') { '-' } else { return Some(part) };
            part = Part::Two(sign, Box::new(part), Box::new(self.product()?));
        }
    }

    /// Products: `a * b / c`.
    fn product(&mut self) -> Option<Part> {
        let mut part = self.one()?;
        loop {
            let sign = if self.take(b'*') { '*' } else if self.take(b'/') { '/' } else { return Some(part) };
            part = Part::Two(sign, Box::new(part), Box::new(self.one()?));
        }
    }

    /// One thing: a number, a name, a function with its numbers, something in brackets, or the opposite of one of these.
    fn one(&mut self) -> Option<Part> {
        if self.take(b'-') {
            return Some(Part::Minus(Box::new(self.one()?)));
        }
        if self.take(b'(') {
            let inside = self.sum()?;
            return self.take(b')').then_some(inside);
        }
        let start = self.at;
        let first = self.next()?;
        if first.is_ascii_digit() || first == b'.' {
            while self.text.get(self.at).is_some_and(|c| c.is_ascii_digit() || *c == b'.') {
                self.at += 1;
            }
            return std::str::from_utf8(&self.text[start..self.at]).ok()?.parse().ok().map(Part::Number);
        }
        while self.text.get(self.at).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') {
            self.at += 1;
        }
        let name = std::str::from_utf8(&self.text[start..self.at]).ok()?;
        if let Some((call, takes)) = CALLS.iter().find(|(call, _)| *call == name) {
            if !self.take(b'(') {
                return None;
            }
            let mut numbers = vec![self.sum()?];
            while self.take(b',') {
                numbers.push(self.sum()?);
            }
            return (self.take(b')') && numbers.len() == *takes).then(|| Part::Call(call, numbers));
        }
        match name {
            "t" => Some(Part::T),
            "pi" => Some(Part::Number(std::f32::consts::PI)),
            "mouse_x" | "mouse_y" => {
                self.mouse = true;
                Some(if name == "mouse_x" { Part::MouseX } else { Part::MouseY })
            }
            "beat" => {
                self.beat = true;
                Some(Part::Beat)
            }
            _ => None,
        }
    }
}

impl Rule {
    /// Reads a rule. Nothing for an empty one, and for one that is not written right.
    pub fn read(text: &str) -> Option<Rule> {
        if text.trim().is_empty() || text.len() > 200 {
            return None;
        }
        let mut reader = Reader { text: text.as_bytes(), at: 0, mouse: false, beat: false };
        let part = reader.sum()?;
        // Nothing may be left over.
        reader.next().is_none().then_some(Rule { part, mouse: reader.mouse, beat: reader.beat })
    }

    /// What the rule gives at this moment. A result that is no number, as after dividing by zero, counts as 0.
    pub fn at(&self, values: &Values) -> f32 {
        let result = work_out(&self.part, values);
        if result.is_finite() { result } else { 0.0 }
    }
}

fn work_out(part: &Part, values: &Values) -> f32 {
    match part {
        Part::Number(number) => *number,
        Part::T => values.t,
        Part::MouseX => values.mouse_x,
        Part::MouseY => values.mouse_y,
        Part::Beat => values.beat,
        Part::Minus(inner) => -work_out(inner, values),
        Part::Two(sign, left, right) => {
            let (left, right) = (work_out(left, values), work_out(right, values));
            match sign {
                '+' => left + right,
                '-' => left - right,
                '*' => left * right,
                _ => left / right,
            }
        }
        Part::Call(call, numbers) => {
            let first = work_out(&numbers[0], values);
            match *call {
                "sin" => first.sin(),
                "cos" => first.cos(),
                "abs" => first.abs(),
                "min" => first.min(work_out(&numbers[1], values)),
                _ => first.max(work_out(&numbers[1], values)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str, values: Values) -> Option<f32> {
        Rule::read(text).map(|rule| rule.at(&values))
    }

    #[test]
    fn rules_are_worked_out() {
        let now = Values { t: 2.0, mouse_x: -0.5, mouse_y: 0.25, beat: 1.0 };
        assert_eq!(at("1 + 2 * 3", now), Some(7.0));
        assert_eq!(at("(1 + 2) * 3", now), Some(9.0));
        assert_eq!(at("-t * 2 - -1", now), Some(-3.0));
        assert_eq!(at("0.5*mouse_x+mouse_y", now), Some(0.0));
        assert_eq!(at("max(beat, 0.5) + min(2, abs(-3))", now), Some(3.0));
        assert!((at("0.02 * sin(t * pi)", now).unwrap()).abs() < 1e-6);
        assert_eq!(at("1 / 0", now), Some(0.0));
    }

    #[test]
    fn wrong_rules_are_not_read() {
        for wrong in ["", "   ", "1 +", "sin()", "sin(1, 2)", "min(1)", "2 3", "(1", "wind", "t)", "1..2"] {
            assert!(Rule::read(wrong).is_none(), "{wrong}");
        }
        let rule = Rule::read("mouse_x + beat").unwrap();
        assert!(rule.mouse && rule.beat);
        assert!(!Rule::read("sin(t)").unwrap().mouse);
    }
}
