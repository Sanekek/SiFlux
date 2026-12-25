use super::*;

/// The table with the most common question of a new user must not lag behind the profiles.
#[test]
fn the_guide_lists_every_board() {
    let guide = include_str!("../../docs/boards.md");
    let count = |family| fixed().filter(|board| board.family() == family).count();
    let known = format!(
        "SiFlux knows {} AVR, {} ESP32 and {} ESP8266 boards",
        count(Family::Avr),
        count(Family::Esp32),
        count(Family::Esp8266)
    );
    assert!(guide.contains(&known), "{known}");
    for (family, title) in
        [(Family::Avr, "AVR boards"), (Family::Esp32, "ESP32 boards"), (Family::Esp8266, "ESP8266 boards")]
    {
        let (_, section) = guide.split_once(&format!("## {title}")).unwrap();
        let section = section.split("\n## ").next().unwrap();
        let rows: Vec<Vec<&str>> = section
            .lines()
            .filter(|line| line.starts_with("| "))
            .skip(2)
            .map(|line| line.trim_matches('|').split('|').map(str::trim).collect())
            .collect();
        let mut names: Vec<_> = fixed().filter(|board| board.family() == family).map(|board| board.name).collect();
        names.dedup();
        assert_eq!(rows.iter().map(|row| row[0]).collect::<Vec<_>>(), names);
        for row in rows {
            let boards: Vec<_> = fixed().filter(|board| board.name == row[0]).collect();
            let simulated = boards.iter().all(|board| crate::live::can_simulate(board.id));
            match family {
                Family::Avr => {
                    let versions: Vec<_> = boards.iter().map(|board| board.processor).collect();
                    let versions = versions.join(", ");
                    assert!(versions.is_empty() || versions == row[1], "{row:?}: {versions}");
                    assert!(simulated, "{row:?}");
                }
                Family::Esp32 => {
                    let settings: Vec<_> = boards[0].settings().map(Setting::name).collect();
                    let settings = if settings.is_empty() { "None".into() } else { settings.join(", ") };
                    assert_eq!(settings, row[1], "{row:?}");
                    assert_eq!(simulated, row[2] != "No", "{row:?}");
                }
                Family::Esp8266 | Family::Added => assert!(!simulated, "{row:?}"),
            }
        }
    }
}
