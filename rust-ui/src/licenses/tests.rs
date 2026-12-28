use super::*;
use crate::{
    App, Dialog,
    tests::{desktop, dialog_click, dialog_labels, frame, key},
};

#[test]
fn every_package_of_the_list_is_one_that_cargo_builds() {
    let entries = entries();
    let lock = include_str!("../../../Cargo.lock").replace("\r\n", "\n");
    let packages: Vec<_> = entries.iter().filter(|entry| entry.link.contains("crates.io")).collect();
    assert!(packages.len() > 150, "{}", packages.len());
    for package in packages {
        let (name, version) = package.title.split_once(' ').unwrap();
        let listed = lock.contains(&format!("name = \"{name}\"\nversion = \"{version}\"\nsource"));
        assert!(listed, "{name} {version} is gone. Run python3 tools/licenses.py");
    }
    for entry in &entries {
        assert!(!entry.license.is_empty() && entry.link.starts_with("https://"), "{}", entry.title);
        assert!(entry.texts.iter().any(|text| text.len() > 400), "{}", entry.title);
    }
    // What SiFlux uses itself, the fonts, and the parts that are not packages.
    for (name, text) in [
        ("SiFlux ", "GNU GENERAL PUBLIC LICENSE"),
        ("egui ", "Emil Ernerfeldt"),
        ("epaint_default_fonts ", "SIL OPEN FONT LICENSE"),
        ("ring ", "Brian Smith"),
        // Only the code of these names them.
        ("ring ", "Simon Sapin"),
        ("winit ", "BEGINNING OF W3C LICENSE"),
        ("khronos_api ", "distribute, sublicense, and/or sell copies of the Materials"),
        ("objc2 ", "Mads Marquart"),
        ("rfd ", "Permission is hereby granted"),
        ("Rust standard library", "The Rust Project Contributors"),
        ("Assistant icons", "LobeHub"),
    ] {
        let entry = entries.iter().find(|entry| entry.title.starts_with(name)).unwrap();
        assert!(entry.texts.iter().any(|one| one.contains(text)), "{name}: {text}");
    }
}

fn window(app: &App) -> &Window {
    match &app.dialog {
        Some(Dialog::Licenses(window)) => window,
        _ => panic!("the window is closed"),
    }
}

#[test]
fn about_leads_to_the_licenses() {
    let (_fixture, mut app, ctx) = desktop();
    dialog_click(&mut app, &ctx, "Help");
    dialog_click(&mut app, &ctx, "About SiFlux");
    let shown = dialog_labels(&mut app, &ctx);
    assert!(shown.contains(env!("CARGO_PKG_VERSION")) && shown.contains("No warranty."), "{shown}");
    dialog_click(&mut app, &ctx, "Licenses");
    let shown = dialog_labels(&mut app, &ctx);
    assert!(shown.contains("GNU GENERAL PUBLIC LICENSE") && shown.contains("ab_glyph"), "{shown}");

    // The search has the keyboard. The arrows go through what it finds.
    frame(&mut app, &ctx, vec![Event::Text("wayland MIT".into())]);
    let shown = dialog_labels(&mut app, &ctx);
    assert!(shown.contains("wayland-client") && !shown.contains("GNU GENERAL"), "{shown}");
    let first = window(&app).found[0];
    let count = window(&app).found.len();
    frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    assert_eq!(window(&app).row, 1);
    for _ in 0..count + 2 {
        frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    }
    let last = count - 1;
    assert_eq!(window(&app).row, last);
    let shown = dialog_labels(&mut app, &ctx);
    let open = &window(&app).entries[window(&app).found[last]];
    assert!(shown.contains(open.link) && window(&app).found[last] != first, "{shown}");

    frame(&mut app, &ctx, vec![Event::Text(" zzz".into())]);
    assert!(dialog_labels(&mut app, &ctx).contains("Nothing found."));
    frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    // First × clears the search; second × closes the window.
    dialog_click(&mut app, &ctx, "×");
    assert!(dialog_labels(&mut app, &ctx).contains("GNU GENERAL PUBLIC LICENSE"));
    dialog_click(&mut app, &ctx, "Copy");
    assert!(dialog_labels(&mut app, &ctx).contains("Copied"));
    dialog_click(&mut app, &ctx, "×");
    assert!(app.dialog.is_none());
}
