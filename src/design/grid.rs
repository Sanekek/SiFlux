//! How the modules of an LED matrix stand and in which order their data runs through them. Its text
//! is what projects save and assistants write. Regular rows are short: `1x4`, or `2x4 snake top` with
//! all of its words. Anything else is a map such as `. 4> . . / 3 2 1 0`: modules have their number in
//! the order of the data, and an arrow says where the top of a turned one points.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt, str::FromStr};

const MOST: usize = 32;
/// Where the top of a module points after each quarter turn.
const ARROWS: [&str; 4] = ["", ">", "v", "<"];

/// Where a module stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// From the top.
    pub row: i16,
    /// From the left.
    pub column: i16,
    /// Quarter turns clockwise. Without one the data comes in on the right.
    pub turns: u8,
}

/// The place of each module, in the order of the data. The rows and columns start at 0.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Grid(Vec<Place>);

/// Rows of the same length that are connected alike. Each starts on the right and is upright, unless
/// it says otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rows {
    pub rows: u8,
    pub columns: u8,
    /// Every second row is turned by 180° and starts where the row before it ends.
    pub snake: bool,
    /// The first row is at the top instead of the bottom.
    pub top: bool,
}

impl From<Rows> for Grid {
    fn from(Rows { rows, columns, snake, top }: Rows) -> Self {
        let (rows, columns) = (i16::from(rows), i16::from(columns));
        let places = (0..rows).flat_map(|n| {
            let turned = snake && n % 2 == 1;
            (0..columns).map(move |i| Place {
                row: if top { n } else { rows - 1 - n },
                column: if turned { i } else { columns - 1 - i },
                turns: if turned { 2 } else { 0 },
            })
        });
        Self(places.collect())
    }
}

impl Grid {
    /// Modules at any places. Only how they stand to each other matters.
    pub fn new(mut places: Vec<Place>) -> Result<Self, String> {
        if !(1..=MOST).contains(&places.len()) {
            return Err(format!("Use 1 to {MOST} modules."));
        }
        let least = |of: fn(&Place) -> i16| places.iter().map(of).min().unwrap_or_default();
        let (top, left) = (least(|place| place.row), least(|place| place.column));
        for place in &mut places {
            place.row = place.row.saturating_sub(top);
            place.column = place.column.saturating_sub(left);
            place.turns %= 4;
        }
        if places.iter().any(|place| place.row.max(place.column) as usize >= MOST) {
            return Err(format!("Keep the modules within {MOST} rows and {MOST} columns."));
        }
        for (n, a) in places.iter().enumerate() {
            if let Some(m) = places[..n].iter().position(|b| (a.row, a.column) == (b.row, b.column)) {
                return Err(format!("Modules {m} and {n} are in the same place."));
            }
        }
        Ok(Self(places))
    }

    pub fn places(&self) -> &[Place] {
        &self.0
    }

    /// The rows and columns that it covers.
    pub fn size(&self) -> (i16, i16) {
        let most = |of: fn(&Place) -> i16| self.0.iter().map(of).max().unwrap_or_default() + 1;
        (most(|place| place.row), most(|place| place.column))
    }

    /// Whether there is a module at every place that it covers.
    pub fn full(&self) -> bool {
        let (rows, columns) = self.size();
        rows as usize * columns as usize == self.0.len()
    }

    /// How its rows are connected, if they are regular.
    pub fn rows(&self) -> Option<Rows> {
        let (rows, columns) = self.size();
        let (rows, columns) = (u8::try_from(rows).ok()?, u8::try_from(columns).ok()?);
        [(false, false), (true, false), (false, true), (true, true)]
            .map(|(snake, top)| Rows { rows, columns, snake, top })
            .into_iter()
            .find(|&rows| Self::from(rows) == *self)
    }

    fn from_map(text: &str) -> Result<Self, String> {
        let mut places = BTreeMap::new();
        let mut count = 0;
        for (row, line) in text.split('/').enumerate() {
            for (column, entry) in line.split_whitespace().enumerate().filter(|(_, entry)| *entry != ".") {
                let number = entry.trim_end_matches(['^', '>', 'v', '<']);
                let arrow = entry[number.len()..].trim_start_matches('^');
                let turns = ARROWS.iter().position(|known| *known == arrow);
                let digits = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
                let (Some(turns), true, Ok(row), Ok(column)) =
                    (turns, digits, i16::try_from(row), i16::try_from(column))
                else {
                    return Err(format!(
                        "{entry} is not a module of a map. Write its number, then > v or < if its top points right, down or left. An empty place is a dot, and / starts the next row."
                    ));
                };
                places.insert(number.parse().unwrap_or(usize::MAX), Place { row, column, turns: turns as u8 });
                count += 1;
            }
        }
        // No number is there twice, and none is missing if the last one fits.
        if places.len() != count || places.last_key_value().is_some_and(|(&last, _)| last >= count) {
            return Err("Number the modules of the map in the order of the data, from 0 and each once.".into());
        }
        Self::new(places.into_values().collect())
    }
}

impl fmt::Display for Grid {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if let Some(Rows { rows, columns, snake, top }) = self.rows() {
            let (snake, top) = (if snake { " snake" } else { "" }, if top { " top" } else { "" });
            return write!(f, "{rows}x{columns}{snake}{top}");
        }
        let (rows, columns) = self.size();
        for row in 0..rows {
            f.write_str(if row > 0 { " / " } else { "" })?;
            for column in 0..columns {
                f.write_str(if column > 0 { " " } else { "" })?;
                match self.0.iter().position(|place| (place.row, place.column) == (row, column)) {
                    Some(n) => write!(f, "{n}{}", ARROWS[usize::from(self.0[n].turns)])?,
                    None => f.write_str(".")?,
                }
            }
        }
        Ok(())
    }
}

impl FromStr for Grid {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let wrong = || {
            format!(
                "Use rows x columns with up to {MOST} modules, such as 1x4 or 2x4, then snake or top if needed."
            )
        };
        let text = text.trim().to_lowercase().replace('×', "x");
        let is_map = |c: char| c.is_ascii_digit() || " ./^>v<".contains(c);
        if text.chars().all(is_map) && text.contains(|c: char| !c.is_ascii_digit()) {
            return Self::from_map(&text);
        }
        // The size may have spaces in it.
        let end = text.find(|c: char| c.is_alphabetic() && c != 'x').unwrap_or(text.len());
        let (size, words) = text.split_at(end);
        let (rows, columns) = size.split_once('x').ok_or_else(wrong)?;
        let number = |text: &str| {
            let text = text.trim();
            let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
            text.parse::<u8>().ok().filter(|&n| digits && n > 0).ok_or_else(wrong)
        };
        let mut rows = Rows { rows: number(rows)?, columns: number(columns)?, snake: false, top: false };
        for word in words.split_whitespace() {
            match word {
                "snake" if !rows.snake => rows.snake = true,
                "top" if !rows.top => rows.top = true,
                _ => return Err(wrong()),
            }
        }
        if usize::from(rows.rows) * usize::from(rows.columns) > MOST {
            return Err(wrong());
        }
        Ok(rows.into())
    }
}

impl TryFrom<String> for Grid {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.parse()
    }
}

impl From<Grid> for String {
    fn from(grid: Grid) -> Self {
        grid.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_text_is_short_and_exact() {
        for (text, saved, modules) in [
            ("1x1", "1x1", 1),
            (" 1 X 4 ", "1x4", 4),
            ("4×2", "4x2", 8),
            ("2x4 top snake", "2x4 snake top", 8),
            ("2x4snake", "2x4 snake", 8),
            ("1x4 snake top", "1x4", 4),
            ("1x32", "1x32", 32),
            ("32x1 top", "32x1 top", 32),
            // Maps, with the least that says the same.
            ("3 2 1 0", "1x4", 4),
            ("4v 5v 6v 7v/3 2 1 0", "2x4 snake", 8),
            (" . . . / . 1^ 0 . / . 2> . / .", "1 0 / 2> .", 3),
            ("0V", "0v", 1),
            (". 4> . . / 3 2 1 0", ". 4> . . / 3 2 1 0", 5),
            ("0 . 1 / . 2< .", "0 . 1 / . 2< .", 3),
            ("0 1 2 3", "0 1 2 3", 4),
        ] {
            let grid: Grid = text.parse().unwrap_or_else(|e| panic!("{text}: {e}"));
            assert_eq!((grid.to_string().as_str(), grid.places().len()), (saved, modules), "{text}");
            assert_eq!(serde_json::to_value(&grid).unwrap(), saved);
            assert_eq!(serde_json::from_value::<Grid>(saved.into()).unwrap(), grid);
        }
        for text in
            ["", "4", "x4", "0x4", "4x0", "8x8", "3x11", "300x1", "+1x4", "1x4x1", "2x4 zigzag", "2x4 top top"]
        {
            assert!(text.parse::<Grid>().unwrap_err().contains("up to 32 modules"), "{text}");
        }
        let long = (0..33).map(|n| n.to_string()).collect::<Vec<_>>().join(" ");
        let wide = format!("0 {} 1", ". ".repeat(31));
        let far = format!("0 {} 1", ". ".repeat(70_000));
        for (text, says) in [
            ("1 2", "from 0 and each once"),
            ("0 0", "from 0 and each once"),
            ("0 2", "from 0 and each once"),
            ("0 99999999999999999999999", "from 0 and each once"),
            ("0 1>>", "1>> is not a module"),
            ("0 1><", "1>< is not a module"),
            ("0 > 1", "> is not a module"),
            ("0 1.", "1. is not a module"),
            (". / .", "1 to 32 modules"),
            (long.as_str(), "1 to 32 modules"),
            (wide.as_str(), "32 rows and 32 columns"),
            (far.as_str(), "1 is not a module"),
        ] {
            let error = text.parse::<Grid>().unwrap_err();
            assert!(error.contains(says), "{text:.20}: {error}");
        }
    }

    #[test]
    fn modules_stand_where_the_data_takes_them() {
        for (short, map) in [
            ("1x4", "3 2 1 0"),
            ("4x1", "3 / 2 / 1 / 0"),
            ("2x4 top", "3 2 1 0 / 7 6 5 4"),
            ("3x2 snake", "5 4 / 2v 3v / 1 0"),
            ("2x2 snake top", "1 0 / 2v 3v"),
        ] {
            assert_eq!(short.parse::<Grid>(), map.parse(), "{short}");
        }
        let grid: Grid = ". 4> . . / 3 2 1 0".parse().unwrap();
        assert_eq!((grid.size(), grid.full(), grid.rows()), ((2, 4), false, None));
        assert_eq!(grid.places()[4], Place { row: 0, column: 1, turns: 1 });
        let grid: Grid = "2x4 snake".parse().unwrap();
        assert!(grid.full());
        assert_eq!(grid.rows(), Some(Rows { rows: 2, columns: 4, snake: true, top: false }));
    }

    #[test]
    fn places_can_start_anywhere() {
        let place = |row, column, turns| Place { row, column, turns };
        let grid = Grid::new(vec![place(-3, 5, 4), place(-3, 4, 7)]).unwrap();
        assert_eq!(grid.to_string(), "1< 0");
        let same = Grid::new(vec![place(0, 0, 0), place(1, 1, 0), place(0, 0, 1)]).unwrap_err();
        assert_eq!(same, "Modules 0 and 2 are in the same place.");
        assert!(Grid::new(vec![]).is_err());
    }
}
