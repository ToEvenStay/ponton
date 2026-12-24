//! Où est le Dock, et de quel côté de l'écran ?
//!
//! On le demande au Dock lui-même, par des fonctions non documentées de macOS : elles
//! ne réclament aucune autorisation, contrairement à l'accessibilité. Cherchées à
//! l'exécution, elles peuvent disparaître sans empêcher Ponton de démarrer.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSRunningApplication, NSScreen};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, NSUserDefaults, ns_string};
use std::ffi::{CStr, c_void};
use std::sync::OnceLock;

/// Espace que le Dock laisse entre lui et le bord de l'écran, compris dans la zone qu'il annonce.
pub const INSET: f64 = 6.0;

/// Bord de l'écran où se trouve le Dock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edge {
    Bottom,
    Left,
    Right,
}

/// Coordonnées AppKit : origine en bas à gauche de l'écran principal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dock {
    /// Le fond visible du Dock.
    pub frame: CGRect,
    pub edge: Edge,
    /// L'écran où il se trouve, sans la barre des menus.
    pub screen: CGRect,
}

struct Api {
    rect: unsafe extern "C" fn(*mut CGRect),
    orientation: unsafe extern "C" fn(*mut i32, *mut i32),
    auto_hide: unsafe extern "C" fn() -> u8,
    /// Taille des icônes, de 0 à 1.
    tile: unsafe extern "C" fn() -> f32,
}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| {
        // SAFETY: recherche par nom ; un symbole absent donne un pointeur nul, écarté ici.
        let find = |name: &CStr| -> Option<*mut c_void> {
            let symbol = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
            (!symbol.is_null()).then_some(symbol)
        };
        // SAFETY: signatures constatées de ces fonctions, stables depuis Mac OS X 10.5.
        unsafe {
            Some(Api {
                rect: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut CGRect)>(find(
                    c"CoreDockGetRect",
                )?),
                orientation: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut i32, *mut i32)>(
                    find(c"CoreDockGetOrientationAndPinning")?,
                ),
                auto_hide: std::mem::transmute::<*mut c_void, unsafe extern "C" fn() -> u8>(find(
                    c"CoreDockGetAutoHideEnabled",
                )?),
                tile: std::mem::transmute::<*mut c_void, unsafe extern "C" fn() -> f32>(find(
                    c"CoreDockGetTileSize",
                )?),
            })
        }
    })
    .as_ref()
}

/// macOS a-t-il encore ce qu'il faut pour situer le Dock ?
pub fn supported() -> bool {
    api().is_some()
}

/// Le Dock se cache-t-il tout seul ?
pub fn auto_hides() -> bool {
    // SAFETY: fonction sans argument, simple lecture.
    api().is_some_and(|api| unsafe { (api.auto_hide)() } != 0)
}

/// Les icônes grossissent-elles au survol ?
pub fn magnifies() -> bool {
    let defaults = NSUserDefaults::standardUserDefaults();
    let dock = defaults.persistentDomainForName(ns_string!("com.apple.dock"));
    let value = dock.and_then(|d| d.objectForKey(ns_string!("magnification")));
    value.and_then(|v| v.downcast::<objc2_foundation::NSNumber>().ok()).is_some_and(|n| n.as_bool())
}

/// `None` quand le Dock est caché.
pub fn read(mtm: MainThreadMarker) -> Option<Dock> {
    let api = api()?;
    let (mut rect, mut orientation, mut pinning) = (CGRect::ZERO, 0, 0);
    // SAFETY: les pointeurs visent des variables locales du bon type.
    unsafe {
        (api.rect)(&mut rect);
        (api.orientation)(&mut orientation, &mut pinning);
    }
    let edge = match orientation {
        3 => Edge::Left,
        4 => Edge::Right,
        _ => Edge::Bottom,
    };
    if rect.size.width.min(rect.size.height) < 1.0 {
        // Un Dock qui se cache annonce une épaisseur nulle, même quand il réapparaît.
        if !auto_hides() || !on_screen() {
            return None;
        }
        // SAFETY: fonction sans argument, simple lecture.
        rect = unfolded(rect, edge, thickness(unsafe { (api.tile)() }.into()));
    }
    let screens = NSScreen::screens(mtm);
    let top = screens.firstObject()?.frame().size.height;
    let area = CGRect::new(CGPoint::new(rect.origin.x, top - rect.origin.y - rect.size.height), rect.size);
    let frame = plate(area, edge)?;
    let screen = screens.iter().find(|s| contains(&s.frame(), center(&frame)))?;
    let (full, free) = (screen.frame(), screen.visibleFrame());
    if !touches(&area, edge, &full) {
        return None;
    }
    let height = free.origin.y + free.size.height - full.origin.y;
    Some(Dock { frame, edge, screen: CGRect::new(full.origin, CGSize::new(full.size.width, height)) })
}

/// Le Dock a-t-il une fenêtre à l'écran ? Il la retire quand il se cache.
fn on_screen() -> bool {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGWindowListCopyWindowInfo(option: u32, relative: u32) -> *mut NSArray<NSDictionary<NSString>>;
    }
    const ON_SCREEN_ONLY: u32 = 1;
    /// Niveau de la fenêtre du Dock, dont le fond d'écran et Mission Control ne se servent pas.
    const LEVEL: isize = 20;
    let docks = NSRunningApplication::runningApplicationsWithBundleIdentifier(ns_string!("com.apple.dock"));
    let Some(dock) = docks.firstObject() else { return false };
    // SAFETY: la fonction donne un tableau dont l'appelant devient propriétaire, ou nul.
    let Some(windows) = (unsafe { Retained::from_raw(CGWindowListCopyWindowInfo(ON_SCREEN_ONLY, 0)) }) else {
        return false;
    };
    let number = |window: &NSDictionary<NSString>, key: &NSString| {
        window.objectForKey(key).and_then(|v| v.downcast::<NSNumber>().ok()).map(|n| n.as_isize())
    };
    windows.iter().any(|w| {
        number(&w, ns_string!("kCGWindowLayer")) == Some(LEVEL)
            && number(&w, ns_string!("kCGWindowOwnerPID")) == Some(dock.processIdentifier() as isize)
    })
}

/// Épaisseur du Dock, bord compris, d'après la taille de ses icônes : de 16 à 128 points.
fn thickness(tile: f64) -> f64 {
    // Rapport mesuré sur macOS 27 : 80 points pour des icônes de 54.
    ((16.0 + 112.0 * tile) * 80.0 / 54.0).round()
}

/// Redonne son épaisseur à un Dock annoncé à plat contre le bord. Origine en haut à gauche.
fn unfolded(mut rect: CGRect, edge: Edge, thickness: f64) -> CGRect {
    match edge {
        Edge::Bottom => {
            rect.origin.y -= thickness - rect.size.height;
            rect.size.height = thickness;
        }
        Edge::Left => rect.size.width = thickness,
        Edge::Right => {
            rect.origin.x -= thickness - rect.size.width;
            rect.size.width = thickness;
        }
    }
    rect
}

/// Le fond visible, sans l'espace qui le sépare du bord. `None` si le Dock est caché ou en train de glisser.
fn plate(area: CGRect, edge: Edge) -> Option<CGRect> {
    let mut frame = area;
    match edge {
        Edge::Bottom => {
            frame.origin.y += INSET;
            frame.size.height -= INSET;
        }
        Edge::Left => {
            frame.origin.x += INSET;
            frame.size.width -= INSET;
        }
        Edge::Right => frame.size.width -= INSET,
    }
    (frame.size.width >= 16.0 && frame.size.height >= 16.0).then_some(frame)
}

/// Quand le Dock change de bord, il annonce un instant le nouveau bord avec son ancienne place.
fn touches(area: &CGRect, edge: Edge, screen: &CGRect) -> bool {
    let distance = match edge {
        Edge::Bottom => area.origin.y - screen.origin.y,
        Edge::Left => area.origin.x - screen.origin.x,
        Edge::Right => screen.origin.x + screen.size.width - area.origin.x - area.size.width,
    };
    distance.abs() <= 2.0
}

pub fn center(r: &CGRect) -> CGPoint {
    CGPoint::new(r.origin.x + r.size.width / 2.0, r.origin.y + r.size.height / 2.0)
}

pub fn contains(r: &CGRect, p: CGPoint) -> bool {
    (r.origin.x..r.origin.x + r.size.width).contains(&p.x)
        && (r.origin.y..r.origin.y + r.size.height).contains(&p.y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::rect;

    #[test]
    fn retire_l_espace_du_bord() {
        let bottom = plate(rect(706.0, 0.0, 507.0, 80.0), Edge::Bottom);
        assert_eq!(bottom, Some(rect(706.0, 6.0, 507.0, 74.0)));
        let left = plate(rect(-1440.0, 200.0, 80.0, 507.0), Edge::Left);
        assert_eq!(left, Some(rect(-1434.0, 200.0, 74.0, 507.0)));
        let right = plate(rect(1840.0, 200.0, 80.0, 507.0), Edge::Right);
        assert_eq!(right, Some(rect(1840.0, 200.0, 74.0, 507.0)));
    }

    #[test]
    fn ecarte_une_annonce_a_cheval_sur_deux_bords() {
        let screen = rect(0.0, 0.0, 1920.0, 1080.0);
        let bottom = rect(706.0, 0.0, 507.0, 80.0);
        assert!(touches(&bottom, Edge::Bottom, &screen));
        assert!(!touches(&bottom, Edge::Left, &screen));
        assert!(!touches(&bottom, Edge::Right, &screen));
        assert!(touches(&rect(1840.0, 272.0, 80.0, 507.0), Edge::Right, &screen));
    }

    #[test]
    fn un_dock_cache_n_a_pas_de_place() {
        assert_eq!(plate(rect(706.0, 0.0, 507.0, 0.0), Edge::Bottom), None);
    }

    #[test]
    fn redonne_son_epaisseur_au_dock_qui_reapparait() {
        // Valeurs relevées sur un vrai Dock, masqué automatiquement.
        let thick = thickness(0.339_285_7);
        assert_eq!(thick, 80.0);
        let area = |x, y, w, h| CGRect::new(CGPoint::new(x, y), CGSize::new(w, h));
        assert_eq!(
            unfolded(area(706.0, 1080.0, 507.0, 0.0), Edge::Bottom, thick),
            area(706.0, 1000.0, 507.0, 80.0)
        );
        assert_eq!(
            unfolded(area(1920.0, 301.0, 0.0, 507.0), Edge::Right, thick),
            area(1840.0, 301.0, 80.0, 507.0)
        );
        assert_eq!(unfolded(area(0.0, 301.0, 0.0, 507.0), Edge::Left, thick), area(0.0, 301.0, 80.0, 507.0));
    }
}
