//! What the displays of a run show.
pub use super::{i2c::Silence, lcd, matrix, oled};

#[derive(Clone, Debug, PartialEq)]
pub enum Picture {
    Matrix(matrix::Picture),
    Oled(oled::Picture),
    Lcd(lcd::Picture),
}

impl Picture {
    /// What the display does, or what is wrong.
    pub fn text(&self) -> String {
        match self {
            Self::Matrix(picture) => picture.state.text(),
            Self::Oled(picture) => picture.state.text(),
            Self::Lcd(picture) => picture.state.text(),
        }
    }

    /// Whether this is what a sketch usually wants. `None` if there is nothing to say.
    pub fn good(&self) -> Option<bool> {
        match self {
            Self::Matrix(picture) => picture.state.good(),
            Self::Oled(picture) => picture.state.good(),
            Self::Lcd(picture) => picture.state.good(),
        }
    }

    /// The same in a word.
    pub fn short(&self) -> &'static str {
        match (self.good(), self) {
            (Some(true), _) => "On",
            (Some(false), _) => "Check",
            (None, Self::Matrix(matrix::Picture { state: matrix::State::ShutDown, .. })) => "Off",
            (None, Self::Oled(oled::Picture { state: oled::State::Off, .. })) => "Off",
            (None, Self::Lcd(lcd::Picture { state: lcd::State::Off | lcd::State::Dark, .. })) => "Off",
            (None, _) => "No data",
        }
    }
}
