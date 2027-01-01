//! Rows of the Files tree. Every folder has a line below it, beside all that it holds.
use super::*;
use std::{collections::BTreeSet, path::PathBuf};

pub(crate) const ROW: f32 = 26.;
/// From the arrow of a folder to its icon and to its name.
const ICON: f32 = 20.;
const NAME: f32 = 35.;

/// A file or a folder in a project, by its path. Folders and files of libraries have the key of their tab.
pub(crate) struct Row {
    pub path: String,
    pub folder: bool,
}

/// Which row the user looks at.
pub(crate) struct Look {
    /// The folder of the open file.
    pub lit: Option<String>,
    /// The row with an open menu.
    pub menu: Option<String>,
    /// The menu is about something else than the open file.
    aside: bool,
}

/// Colors and places for what a row shows.
pub(crate) struct Place {
    pub ink: Color32,
    pub arrow: Pos2,
    pub icon: Pos2,
    pub name: Pos2,
}

pub(super) fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

pub(crate) fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or_default()
}

/// The name of a file on its tab, with its folders only if another tab has the same name.
pub(super) fn tab_name(tab: &str, tabs: &[String]) -> String {
    let long = crate::libraries::tab_label(tab);
    let short = name_of(&long);
    let clash = |other: &String| other != tab && name_of(&crate::libraries::tab_label(other)) == short;
    if tabs.iter().any(clash) { long } else { short.into() }
}

/// Adds what is below `prefix`, the folders first. `names` are sorted and all start with it.
pub(crate) fn add_rows(rows: &mut Vec<Row>, names: &[&str], prefix: &str, folded: &BTreeSet<String>) {
    let inside = |name: &str| name[prefix.len()..].split_once('/').map(|(folder, _)| format!("{prefix}{folder}"));
    let folders: BTreeSet<_> = names.iter().filter_map(|name| inside(name)).collect();
    for path in folders {
        let below = format!("{path}/");
        let open = !folded.contains(&path);
        rows.push(Row { path, folder: true });
        if open {
            let names: Vec<_> = names.iter().copied().filter(|name| name.starts_with(&below)).collect();
            add_rows(rows, &names, &below, folded);
        }
    }
    let files = names.iter().filter(|name| inside(name).is_none());
    rows.extend(files.map(|name| Row { path: (*name).to_owned(), folder: false }));
}

/// Whether this click came soon after another one. egui counts clicks on neighbors too, so three can be two here.
pub(crate) fn clicked_again(res: &Response) -> bool {
    res.double_clicked() || res.triple_clicked()
}

/// Paints the back of a row and the lines of the folders that it is in. The path of the project is empty.
pub(crate) fn paint_row(
    p: &Painter,
    rect: Rect,
    path: &str,
    look: &Look,
    res: &Response,
    active: bool,
    ink: Color32,
) -> Place {
    // The brightest row is the one that a menu is about.
    let (fill, ink) = match (res.context_menu_opened(), active, res.hovered()) {
        (true, ..) => (Some(0x3a3d42), Color32::WHITE),
        (_, true, _) if look.aside => (Some(0x202225), ink),
        (_, true, _) => (Some(0x303236), Color32::WHITE),
        (_, _, hovered) => (hovered.then_some(0x242629), ink),
    };
    if let Some(fill) = fill {
        p.rect_filled(rect, 0., rgb(fill));
    }
    let x = |depth: usize| rect.left() + 11.5 + 18. * depth as f32;
    let mut depth = 0;
    if !path.is_empty() {
        let folders = std::iter::once("").chain(path.match_indices('/').map(|(end, _)| &path[..end]));
        for folder in folders {
            let lit = look.lit.as_deref() == Some(folder);
            p.vline(x(depth), rect.y_range(), Stroke::new(1_f32, rgb(if lit { 0x70757d } else { 0x34363a })));
            depth += 1;
        }
    }
    let at = |right: f32| pos2(x(depth) + right, rect.center().y);
    Place { ink, arrow: at(0.), icon: at(ICON), name: at(NAME) }
}

pub(crate) const NAME_INK: Color32 = rgb(0xc7c9cc);

/// What a row shows after the pointer rests on it.
pub(crate) fn path_hint(ui: &mut Ui, path: &str) {
    ui.add(Label::new(path).wrap_mode(TextWrapMode::Extend));
}

/// Writes a name that ends before `right`.
pub(crate) fn paint_name(p: &Painter, at: Pos2, right: f32, name: &str, color: Color32) {
    let name = fit_label(p, name, &FontId::monospace(13.), right - at.x);
    text(p, at, Align2::LEFT_CENTER, &name, 13., color);
}

pub(crate) fn file_icon(p: &Painter, center: Pos2, color: Color32) {
    let at = center + vec2(-4.5, -6.);
    p.add(Shape::line(
        vec![at, at + vec2(5., 0.), at + vec2(9., 4.), at + vec2(9., 12.), at + vec2(0., 12.), at],
        Stroke::new(1.2_f32, color),
    ));
}

impl App {
    /// The file whose row is lit.
    pub(super) fn open_row(&self) -> &str {
        if self.wiring { crate::project::CIRCUIT } else { &self.active }
    }

    /// Starts a frame of the tree. The menu is the one of the last frame.
    pub(super) fn look(&mut self) -> Look {
        if self.panes.selection.as_ref().is_some_and(|s| s.active != self.open_row()) {
            self.panes.clear_selection();
        }
        let menu = self.panes.menu.take();
        let selection = self.panes.selection.as_ref();
        let aside = menu.as_ref().is_some_and(|menu| !selection.is_some_and(|s| s.names.contains(menu)));
        let open = self.open_row();
        let listed = self.wiring || self.project.has_text(open);
        Look { lit: listed.then(|| folder_of(open).to_owned()), menu, aside }
    }

    /// Where a file or folder is, for people to read. The path of the project is empty.
    pub(crate) fn place_of(&self, path: &str) -> String {
        if !self.saved {
            return if path.is_empty() { &self.project.name } else { path }.into();
        }
        // The project has only the libraries that the user edits.
        let inside = match path.strip_prefix(crate::libraries::PREFIX) {
            Some(rest) => {
                let dir = rest.split('/').next().unwrap_or_default();
                self.project.library(dir).is_some_and(|library| library.edited.is_some())
            }
            None => true,
        };
        let Some(book) = self.project_book().location().ok().filter(|_| inside) else { return path.into() };
        let place =
            book.join(&self.project.name).components().chain(std::path::Path::new(path).components()).collect();
        in_home(place, std::env::home_dir())
    }
}

/// Writes `~` for the home folder.
fn in_home(place: PathBuf, home: Option<PathBuf>) -> String {
    let home = home.filter(|home| home.components().count() > 1);
    match home.and_then(|home| place.strip_prefix(home).ok().map(|rest| std::path::Path::new("~").join(rest))) {
        Some(short) => short.display().to_string(),
        None => place.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_come_first_and_fold() {
        let names = ["README", "src/lock/lock.cpp", "src/lock/lock.h", "src/lock2/a.h", "src/sensors.h"];
        let shown = |folded: &[&str]| {
            let mut rows = Vec::new();
            add_rows(&mut rows, &names, "", &folded.iter().map(|&path| path.to_owned()).collect());
            rows.into_iter().map(|row| if row.folder { row.path + "/" } else { row.path }).collect::<Vec<_>>()
        };
        assert_eq!(
            shown(&[]),
            [
                "src/",
                "src/lock/",
                "src/lock/lock.cpp",
                "src/lock/lock.h",
                "src/lock2/",
                "src/lock2/a.h",
                "src/sensors.h",
                "README"
            ]
        );
        assert_eq!(
            shown(&["src/lock"]),
            ["src/", "src/lock/", "src/lock2/", "src/lock2/a.h", "src/sensors.h", "README"]
        );
        assert_eq!(shown(&["src"]), ["src/", "README"]);
    }

    #[test]
    fn tabs_show_folders_only_to_tell_files_apart() {
        let tabs = ["src/a.h", "libraries/Servo/src/a.h", "src/b.h", "compare:libraries/Servo/src/a.h"];
        let tabs = tabs.map(str::to_owned);
        let names = tabs.each_ref().map(|tab| tab_name(tab, &tabs));
        assert_eq!(names, ["src/a.h", "Servo/src/a.h", "b.h", "a.h · diff"]);
        assert_eq!(tab_name("src/a.h", &tabs[..1]), "a.h");
    }

    #[test]
    fn paths_are_short_at_home() {
        let home = std::env::temp_dir().join("me");
        let place = home.join("SiFlux").join("Door");
        let short = std::path::Path::new("~").join("SiFlux").join("Door").display().to_string();
        assert_eq!(in_home(place.clone(), Some(home)), short);
        assert_eq!(in_home(place.clone(), Some(std::env::temp_dir().join("m"))), place.display().to_string());
        assert_eq!(in_home(place.clone(), None), place.display().to_string());
    }
}
