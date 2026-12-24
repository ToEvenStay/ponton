//! Planche d'aperçus pour vérifier le dessin sans Dock ni Spotify :
//! `cargo run -- --draw planche.png pochette.jpg`

use crate::board::{Board, Heart, decode};
use crate::dock::{Dock, Edge};
use crate::layout::{Anchor, Side, moor, rect};
use crate::spotify::{Status, Track, location};
use objc2::rc::Retained;
use objc2::{ClassType, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication,
    NSBitmapImageFileType, NSBox, NSBoxType, NSColor, NSView, NSWorkspace,
};
use objc2_foundation::NSDictionary;
use std::time::Instant;

pub fn draw(mtm: MainThreadMarker, target: &str, cover: Option<&str>) {
    let _app = NSApplication::sharedApplication(mtm);
    let cover = cover.and_then(|path| std::fs::read(path).ok()).and_then(|data| decode(&data));
    let icon =
        location().and_then(|url| url.path()).map(|path| NSWorkspace::sharedWorkspace().iconForFile(&path));
    let track = |title: &str, artist: &str, playing| {
        Status::Ready(Track {
            uri: String::new(),
            title: title.into(),
            artist: artist.into(),
            cover: String::new(),
            playing,
            duration: 200.0,
            position: 70.0,
            read_at: Instant::now(),
            volume: 60,
        })
    };
    let long = track("Un titre bien trop long pour tenir", "Une artiste, et ses nombreux invités", true);
    let screen = rect(0.0, 0.0, 1920.0, 1050.0);
    // Longueur et épaisseur du Dock : du plus de place au moins de place, puis petit et grand.
    let cases = [
        (500.0, 74.0, track("Clair de lune", "Claude Debussy", false)),
        (500.0, 74.0, long.clone()),
        (1240.0, 74.0, long.clone()),
        (1450.0, 74.0, long.clone()),
        (1600.0, 74.0, long.clone()),
        (500.0, 44.0, long.clone()),
        (500.0, 110.0, long),
        (500.0, 74.0, track("", "", false)),
        (500.0, 74.0, Status::Closed),
        (500.0, 74.0, Status::NotAskedYet),
        (500.0, 74.0, Status::Refused),
    ];
    let sheet = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, 1180.0, 1300.0));
    for (column, dark) in [false, true].into_iter().enumerate() {
        let ground = NSBox::initWithFrame(NSBox::alloc(mtm), rect(column as f64 * 590.0, 0.0, 590.0, 1300.0));
        ground.setBoxType(NSBoxType::Custom);
        ground.setBorderWidth(0.0);
        ground.setFillColor(&NSColor::colorWithWhite_alpha(if dark { 0.16 } else { 0.93 }, 1.0));
        sheet.addSubview(&ground);
        let mut top = 1285.0;
        let mut place = |dock: Dock, status: &Status, x: f64, advance: bool| {
            let playable = matches!(status, Status::Ready(_));
            let Some((frame, layout)) = moor(&dock, Side::Before, Anchor::Dock, playable, !dark) else {
                return;
            };
            let board = Board::new(mtm);
            // SAFETY: constantes exportées par AppKit.
            let look = unsafe { if dark { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua } };
            board.setAppearance(NSAppearance::appearanceNamed(look).as_deref());
            let y = top - frame.size.height;
            board.setFrame(rect(x, y, frame.size.width, frame.size.height));
            board.set_icon(icon.clone());
            board.set_cover(cover.clone().filter(|_| playable));
            board.set_layout(layout);
            board.set_heart(if advance { Heart::Off } else { Heart::On });
            board.set_status(status.clone());
            sheet.addSubview(board.as_super());
            if advance {
                top = y - 16.0;
            }
        };
        let x = column as f64 * 590.0 + 15.0;
        for (length, thickness, status) in &cases {
            let frame = rect((1920.0 - length) / 2.0, 6.0, *length, *thickness);
            place(Dock { frame, edge: Edge::Bottom, screen }, status, x, true);
        }
        let upright = Dock { frame: rect(6.0, 290.0, 74.0, 500.0), edge: Edge::Left, screen };
        place(upright, &cases[1].2, x + 480.0, false);
    }
    save(&sheet, target);
}

fn save(view: &Retained<NSView>, target: &str) {
    let Some(image) = view.bitmapImageRepForCachingDisplayInRect(view.bounds()) else { return };
    view.cacheDisplayInRect_toBitmapImageRep(view.bounds(), &image);
    // SAFETY: aucune option passée.
    let data =
        unsafe { image.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) };
    if let Some(data) = data
        && let Err(error) = std::fs::write(target, data.to_vec())
    {
        eprintln!("{target} : {error}");
    }
}
