//! Line icons for the titles of windows.
use crate::theme::{MUTED, rgb};
use eframe::egui::*;

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Save,
    Quit,
    Warning,
    NewFile,
    RenameFile,
    Copy,
    Revert,
    Key,
}

impl Icon {
    /// Fills 18 × 18 points from `min`.
    pub fn paint(self, p: &Painter, min: Pos2) {
        let at = |x, y| min + vec2(x, y);
        let color = if matches!(self, Self::Warning) { rgb(0xdfbf93) } else { MUTED };
        let stroke = Stroke::new(1.4_f32, color);
        let line = |points: &[(f32, f32)]| {
            p.add(Shape::line(points.iter().map(|&(x, y)| at(x, y)).collect(), stroke));
        };
        let outline = |points: &[(f32, f32)]| {
            p.add(Shape::closed_line(points.iter().map(|&(x, y)| at(x, y)).collect(), stroke));
        };
        match self {
            Self::Save => {
                outline(&[(2., 2.), (13., 2.), (16., 5.), (16., 16.), (2., 16.)]);
                line(&[(6., 2.), (6., 7.), (12., 7.), (12., 2.)]);
                line(&[(5., 16.), (5., 10.), (13., 10.), (13., 16.)]);
            }
            Self::Quit => {
                line(&[(9., 2.), (2., 2.), (2., 16.), (9., 16.)]);
                line(&[(6., 9.), (16., 9.)]);
                line(&[(12., 5.), (16., 9.), (12., 13.)]);
            }
            Self::Warning => {
                outline(&[(9., 2.5), (16.5, 16.), (1.5, 16.)]);
                line(&[(9., 7.), (9., 11.5)]);
                p.circle_filled(at(9., 13.8), 0.9, color);
            }
            Self::NewFile | Self::RenameFile => {
                outline(&[(2., 1.5), (9., 1.5), (14., 6.5), (14., 16.5), (2., 16.5)]);
                line(&[(9., 1.5), (9., 6.5), (14., 6.5)]);
                line(&[(5., 11.), (11., 11.)]);
                if matches!(self, Self::NewFile) {
                    line(&[(8., 8.), (8., 14.)]);
                } else {
                    line(&[(5., 14.), (11., 14.)]);
                }
            }
            Self::Revert => {
                line(&[(3., 3.), (3., 8.), (8., 8.)]);
                // Most of a circle around the middle, from the arrow to below it.
                let turn = (0..=24).map(|i| (205. + 12.5 * i as f32).to_radians());
                line(&turn.map(|a| (9. + 6. * a.cos(), 10. + 6. * a.sin())).collect::<Vec<_>>());
            }
            Self::Key => {
                p.circle_stroke(at(5.5, 9.), 3.5, stroke);
                line(&[(9., 9.), (16., 9.), (16., 12.5)]);
                line(&[(12.8, 9.), (12.8, 11.5)]);
            }
            Self::Copy => {
                outline(&[(6., 5.), (15., 5.), (15., 16.), (6., 16.)]);
                line(&[(12., 5.), (12., 2.), (3., 2.), (3., 13.), (6., 13.)]);
            }
        }
    }
}
