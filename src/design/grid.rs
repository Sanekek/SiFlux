//! How the modules of an LED matrix stand and in which order their data runs through them. Its text
//! is what projects save and assistants write: `1x4`, or `2x4 snake top` with all of its words.
use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

const MOST: u16 = 32;

/// Every row starts on the right and its modules are upright, unless it says otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Grid {
    pub rows: u8,
    pub columns: u8,
    /// Every second row is turned by 180° and starts where the row before it ends.
    pub snake: bool,
    /// The first row is at the top instead of the bottom.
    pub top: bool,
}

/// Where a module stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// Counted from the row that gets the data first.
    pub row: u8,
    /// Counted from the right.
    pub column: u8,
    /// By 180°.
    pub turned: bool,
}

impl Grid {
    pub fn modules(&self) -> usize {
        usize::from(self.rows) * usize::from(self.columns)
    }

    /// The place of each module, in the order of the data.
    pub fn places(self) -> impl Iterator<Item = Place> {
        (0..self.rows).flat_map(move |row| {
            let turned = self.snake && row % 2 == 1;
            (0..self.columns).map(move |n| Place {
                row,
                column: if turned { self.columns - 1 - n } else { n },
                turned,
            })
        })
    }

    /// Its size without the order of the rows.
    pub fn size(&self) -> String {
        format!("{}x{}", self.rows, self.columns)
    }
}

impl fmt::Display for Grid {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let (snake, top) = (if self.snake { " snake" } else { "" }, if self.top { " top" } else { "" });
        write!(f, "{}{snake}{top}", self.size())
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
        // The size may have spaces in it.
        let end = text.find(|c: char| c.is_alphabetic() && c != 'x').unwrap_or(text.len());
        let (size, words) = text.split_at(end);
        let (rows, columns) = size.split_once('x').ok_or_else(wrong)?;
        let number = |text: &str| {
            let text = text.trim();
            let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
            text.parse::<u8>().ok().filter(|&n| digits && n > 0).ok_or_else(wrong)
        };
        let mut grid = Self { rows: number(rows)?, columns: number(columns)?, snake: false, top: false };
        for word in words.split_whitespace() {
            match word {
                "snake" if !grid.snake => grid.snake = true,
                "top" if !grid.top => grid.top = true,
                _ => return Err(wrong()),
            }
        }
        if u16::from(grid.rows) * u16::from(grid.columns) > MOST {
            return Err(wrong());
        }
        // One row has no order.
        if grid.rows == 1 {
            (grid.snake, grid.top) = (false, false);
        }
        Ok(grid)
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
        ] {
            let grid: Grid = text.parse().unwrap();
            assert_eq!((grid.to_string().as_str(), grid.modules()), (saved, modules), "{text}");
            assert_eq!(serde_json::to_value(grid).unwrap(), saved);
            assert_eq!(serde_json::from_value::<Grid>(saved.into()).unwrap(), grid);
        }
        for text in
            ["", "4", "x4", "0x4", "4x0", "8x8", "3x11", "300x1", "+1x4", "1x4x1", "2x4 zigzag", "2x4 top top"]
        {
            assert!(text.parse::<Grid>().unwrap_err().contains("up to 32 modules"), "{text}");
        }
    }

    #[test]
    fn modules_stand_where_the_data_takes_them() {
        // Numbers from the right, starting with the row that gets the data first.
        let order = |text: &str| {
            let grid: Grid = text.parse().unwrap();
            let mut order = vec![vec![0; usize::from(grid.columns)]; usize::from(grid.rows)];
            for (n, place) in grid.places().enumerate() {
                order[usize::from(place.row)][usize::from(place.column)] = n;
                assert_eq!(place.turned, grid.snake && place.row % 2 == 1);
            }
            order
        };
        assert_eq!(order("1x4"), [[0, 1, 2, 3]]);
        assert_eq!(order("2x4 top"), [[0, 1, 2, 3], [4, 5, 6, 7]]);
        assert_eq!(order("3x2 snake"), [[0, 1], [3, 2], [4, 5]]);
    }
}
