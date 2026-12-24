//! Mise en page du panneau et place à côté du Dock. Que du calcul, sans interface.

use crate::dock::{Dock, Edge, INSET};
use crate::spotify::Command;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};

/// Espace entre le Dock et le panneau.
const GAP: f64 = 8.0;
/// Hauteur du Dock pour laquelle les mesures ci-dessous sont données.
const REFERENCE: f64 = 74.0;

/// Avant ou après le Dock : à gauche ou à droite, au-dessus ou en dessous s'il est vertical.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Before,
    After,
}

impl Side {
    pub const ALL: [Self; 2] = [Self::Before, Self::After];
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    Dock,
    Middle,
    Edge,
}

impl Anchor {
    pub const ALL: [Self; 3] = [Self::Dock, Self::Middle, Self::Edge];
}

/// Ce que montre le panneau, avec l'origine en haut à gauche. Ce qui manque n'avait pas la place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub size: CGSize,
    pub scale: f64,
    pub cover: CGRect,
    pub title: Option<CGRect>,
    pub detail: Option<CGRect>,
    pub progress: Option<CGRect>,
    /// Liker, et ranger dans une playlist : avec un compte relié.
    pub like: Option<CGRect>,
    pub list: Option<CGRect>,
    pub keys: Vec<(Command, CGRect)>,
    pub speaker: Option<CGRect>,
    pub volume: Option<CGRect>,
}

pub fn rect(x: f64, y: f64, width: f64, height: f64) -> CGRect {
    CGRect::new(CGPoint::new(x, y), CGSize::new(width, height))
}

/// Espace libre à côté du Dock, marges déduites.
fn free(dock: &Dock, side: Side) -> CGRect {
    let (d, s) = (&dock.frame, &dock.screen);
    match dock.edge {
        Edge::Bottom => {
            let (from, to) = match side {
                Side::Before => (s.origin.x + INSET, d.origin.x - GAP),
                Side::After => (d.origin.x + d.size.width + GAP, s.origin.x + s.size.width - INSET),
            };
            rect(from, d.origin.y, (to - from).max(0.0), d.size.height)
        }
        // L'axe vertical d'AppKit monte : « avant » le Dock, c'est au-dessus.
        _ => {
            let (from, to) = match side {
                Side::Before => (d.origin.y + d.size.height + GAP, s.origin.y + s.size.height - INSET),
                Side::After => (s.origin.y + INSET, d.origin.y - GAP),
            };
            rect(d.origin.x, from, d.size.width, (to - from).max(0.0))
        }
    }
}

/// Dispose le lecteur dans la place disponible, et dit où poser le panneau.
/// `None` s'il n'y a même pas de place pour la pochette.
pub fn moor(
    dock: &Dock,
    side: Side,
    anchor: Anchor,
    playable: bool,
    linked: bool,
) -> Option<(CGRect, Layout)> {
    let free = free(dock, side);
    let across = dock.edge == Edge::Bottom;
    let layout = if across {
        row(free.size.width, free.size.height, playable, linked)?
    } else {
        column(free.size.height, free.size.width, playable, linked)?
    };
    let spare =
        if across { free.size.width - layout.size.width } else { free.size.height - layout.size.height };
    // Le Dock est au bout de l'espace libre à gauche et en dessous, au début sinon.
    let dock_at_end = across == (side == Side::Before);
    let shift = match anchor {
        Anchor::Middle => (spare / 2.0).round(),
        Anchor::Dock => {
            if dock_at_end {
                spare
            } else {
                0.0
            }
        }
        Anchor::Edge => {
            if dock_at_end {
                0.0
            } else {
                spare
            }
        }
    };
    let (dx, dy) = if across { (shift, 0.0) } else { (0.0, shift) };
    let frame = CGRect::new(CGPoint::new(free.origin.x + dx, free.origin.y + dy), layout.size);
    Some((frame, layout))
}

/// Du plus complet au plus simple : largeur du texte, nombre de boutons, réglage du volume.
const PLAYER: [(f64, usize, bool); 8] = [
    (176.0, 3, true),
    (130.0, 3, true),
    (150.0, 3, false),
    (96.0, 3, false),
    (0.0, 3, true),
    (0.0, 3, false),
    (0.0, 1, false),
    (0.0, 0, false),
];
/// Spotify fermé ou pas encore relié : un message, ou l'icône seule.
const MESSAGE: [(f64, usize, bool); 3] = [(196.0, 0, false), (150.0, 0, false), (0.0, 0, false)];

/// Le like et les playlists restent le plus longtemps : seuls lecture et pochette leur survivent.
fn choices(playable: bool, linked: bool) -> impl Iterator<Item = (f64, usize, bool, bool)> {
    let all: &[_] = if playable { &PLAYER } else { &MESSAGE };
    let with = all.iter().filter(move |c| playable && linked && c.1 > 0);
    let without = all.iter().filter(move |c| !(playable && linked) || c.1 <= 1);
    with.map(|&(text, keys, volume)| (text, keys, volume, true))
        .chain(without.map(|&(text, keys, volume)| (text, keys, volume, false)))
}

/// Une seule commande : lecture ou pause.
fn commands(count: usize) -> &'static [Command] {
    match count {
        0 => &[],
        1 => &[Command::Toggle],
        _ => &[Command::Previous, Command::Toggle, Command::Next],
    }
}

/// Largeur des boutons de like et de playlists.
const TOOL: f64 = 28.0;

/// Dock en bas : tout tient sur une ligne, à la hauteur du Dock.
fn row(room: f64, height: f64, playable: bool, linked: bool) -> Option<Layout> {
    choices(playable, linked)
        .map(|(text, keys, volume, tools)| line(height, text, keys, volume, tools, playable))
        .find(|l| l.size.width <= room)
}

fn line(height: f64, text: f64, keys: usize, volume: bool, tools: bool, playable: bool) -> Layout {
    let s = height / REFERENCE;
    // Un texte trop étroit ne se lit plus, même à côté d'un petit Dock.
    let wide = s.clamp(0.8, 1.3);
    let pad = 9.0 * s;
    let side = height - 2.0 * pad;
    let mut layout = Layout { scale: s, cover: rect(pad, pad, side, side), ..Layout::default() };
    let mut x = pad + side;
    if text > 0.0 {
        x += 12.0 * s;
        let width = text * wide;
        let (title, detail, bar) = ((17.0 * s).max(14.0), 15.0 * s, 3.0);
        // Sous cette hauteur, une seule ligne reste lisible.
        let detailed = height >= 52.0;
        let lines = title + if detailed { detail } else { 0.0 };
        let below = if playable { 5.0 * s + bar } else { 0.0 };
        let mut y = (height - lines - below) / 2.0;
        layout.title = Some(rect(x, y, width, title));
        y += title;
        if detailed {
            layout.detail = Some(rect(x, y, width, detail));
            y += detail;
        }
        layout.progress = playable.then(|| rect(x, y + 5.0 * s, width, bar));
        x += width;
    }
    let key = 34.0 * s;
    if tools {
        x += 6.0 * s;
        let tool = |x| Some(rect(x, (height - key) / 2.0, TOOL * s, key));
        (layout.like, layout.list) = (tool(x), tool(x + TOOL * s));
        x += 2.0 * TOOL * s;
    }
    if keys > 0 {
        x += if tools { 4.0 } else { 8.0 } * s;
        for &command in commands(keys) {
            layout.keys.push((command, rect(x, (height - key) / 2.0, key, key)));
            x += key;
        }
    }
    if volume {
        x += 4.0 * s;
        layout.speaker = Some(rect(x, (height - key) / 2.0, 28.0 * s, key));
        x += 28.0 * s + 4.0;
        layout.volume = Some(rect(x, (height - 4.0) / 2.0, 76.0 * wide, 4.0));
        x += 76.0 * wide + 7.0 * s;
    }
    // Un cercle de survol au bord n'a pas besoin de toute la marge.
    x += if keys > 0 && !volume { 5.0 * s } else { pad };
    layout.size = CGSize::new(x.round(), height);
    layout
}

/// Dock sur un côté : la pochette, et les boutons dessous.
fn column(room: f64, width: f64, playable: bool, linked: bool) -> Option<Layout> {
    let s = width / REFERENCE;
    let pad = 9.0 * s;
    let side = width - 2.0 * pad;
    choices(playable, linked).filter(|c| c.0 == 0.0 && !c.2).find_map(|(_, keys, _, tools)| {
        let mut layout = Layout { scale: s, cover: rect(pad, pad, side, side), ..Layout::default() };
        let key = 34.0 * s;
        let mut y = pad + side;
        if keys > 0 {
            y += 4.0 * s;
            for &command in commands(keys) {
                layout.keys.push((command, rect((width - key) / 2.0, y, key, key)));
                y += key;
            }
            y += 4.0 * s;
            if tools {
                let tool = |x| Some(rect(x, y, TOOL * s, key));
                (layout.like, layout.list) = (tool(width / 2.0 - TOOL * s), tool(width / 2.0));
                y += key + 4.0 * s;
            }
        } else {
            y += pad;
        }
        layout.size = CGSize::new(width, y.round());
        (layout.size.height <= room).then_some(layout)
    })
}

/// Agrandi de `by` de chaque côté.
pub fn grown(r: &CGRect, by: f64) -> CGRect {
    rect(r.origin.x - by, r.origin.y - by, r.size.width + 2.0 * by, r.size.height + 2.0 * by)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dock(edge: Edge, length: f64, thickness: f64) -> Dock {
        let screen = rect(0.0, 0.0, 1920.0, 1050.0);
        let frame = match edge {
            Edge::Bottom => rect((1920.0 - length) / 2.0, 6.0, length, thickness),
            Edge::Left => rect(6.0, (1080.0 - length) / 2.0, thickness, length),
            Edge::Right => rect(1914.0 - thickness, (1080.0 - length) / 2.0, thickness, length),
        };
        Dock { frame, edge, screen }
    }

    fn inside(outer: &CGRect, inner: &CGRect) -> bool {
        inner.origin.x >= outer.origin.x - 0.01
            && inner.origin.y >= outer.origin.y - 0.01
            && inner.origin.x + inner.size.width <= outer.origin.x + outer.size.width + 0.51
            && inner.origin.y + inner.size.height <= outer.origin.y + outer.size.height + 0.51
    }

    fn overlap(a: &CGRect, b: &CGRect) -> bool {
        a.origin.x + 0.01 < b.origin.x + b.size.width
            && b.origin.x + 0.01 < a.origin.x + a.size.width
            && a.origin.y + 0.01 < b.origin.y + b.size.height
            && b.origin.y + 0.01 < a.origin.y + a.size.height
    }

    #[test]
    fn ne_deborde_jamais_et_ne_touche_pas_le_dock() {
        for edge in [Edge::Bottom, Edge::Left, Edge::Right] {
            for thickness in [24.0, 40.0, 74.0, 110.0, 146.0] {
                for length in (100..1900).step_by(50) {
                    let dock = dock(edge, length as f64, thickness);
                    for side in Side::ALL {
                        for anchor in Anchor::ALL {
                            for (playable, linked) in [(true, true), (true, false), (false, true)] {
                                let Some((frame, l)) = moor(&dock, side, anchor, playable, linked) else {
                                    continue;
                                };
                                assert_eq!(l.like.is_some(), l.list.is_some());
                                assert!(playable && linked || l.like.is_none());
                                assert!(inside(&dock.screen, &frame), "{dock:?} {frame:?}");
                                assert!(!overlap(&dock.frame, &frame), "{dock:?} {frame:?}");
                                let whole = CGRect::new(CGPoint::ZERO, l.size);
                                let mut parts = vec![l.cover];
                                parts.extend(
                                    [l.title, l.detail, l.progress, l.like, l.list, l.speaker, l.volume]
                                        .iter()
                                        .flatten(),
                                );
                                parts.extend(l.keys.iter().map(|k| k.1));
                                for (i, part) in parts.iter().enumerate() {
                                    assert!(inside(&whole, part), "{l:?}");
                                    assert!(parts[..i].iter().all(|p| !overlap(p, part)), "{l:?}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn montre_tout_quand_il_y_a_la_place() {
        let (frame, layout) =
            moor(&dock(Edge::Bottom, 507.0, 74.0), Side::Before, Anchor::Dock, true, true).expect("place");
        assert_eq!(layout.keys.len(), 3);
        assert!(layout.like.is_some() && layout.volume.is_some() && layout.detail.is_some());
        assert_eq!(frame.origin.x + frame.size.width, 706.5 - GAP);
        assert_eq!(frame.size.height, 74.0);
    }

    #[test]
    fn se_simplifie_puis_s_efface_faute_de_place() {
        let at =
            |length, linked| moor(&dock(Edge::Bottom, length, 74.0), Side::After, Anchor::Dock, true, linked);
        assert!(at(1300.0, false).is_some_and(|(_, l)| l.volume.is_none() && l.title.is_some()));
        // Les likes et les playlists restent plus longtemps que le titre.
        assert!(at(1300.0, true).is_some_and(|(_, l)| l.like.is_some() && l.title.is_none()));
        assert!(at(1720.0, true).is_some_and(|(_, l)| l.keys.is_empty()));
        assert!(at(1860.0, true).is_none());
    }

    #[test]
    fn se_place_au_bord_ou_contre_un_dock_vertical() {
        let dock = dock(Edge::Left, 500.0, 74.0);
        let y = |side, anchor| moor(&dock, side, anchor, true, true).expect("place").0;
        let above = y(Side::Before, Anchor::Dock);
        assert_eq!(above.origin.y, 790.0 + GAP);
        let top = y(Side::Before, Anchor::Edge);
        assert_eq!(top.origin.y + top.size.height, 1050.0 - INSET);
        let below = y(Side::After, Anchor::Dock);
        assert_eq!(below.origin.y + below.size.height, 290.0 - GAP);
    }
}
