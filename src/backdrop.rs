//! Luminosité de ce qui se trouve derrière le panneau, pour choisir une encre lisible.
//!
//! Le Dock adapte son verre au fond d'écran. macOS ne donne pas cette mesure aux autres apps par une
//! voie publique, et l'image du fond d'écran ne dit pas ce qui est affiché. On emploie donc
//! `CABackdropLayer`, cherchée à l'exécution : sans elle, le panneau garde un verre toujours lisible.

use crate::layout::rect;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, NSObjectProtocol};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSView,
};
use objc2_foundation::NSObject;
use objc2_quartz_core::{CAAutoresizingMask, CALayer};
use std::cell::Cell;

/// Secondes entre deux mesures.
const PACE: f64 = 1.0;
/// Deux seuils, pour ne pas hésiter autour d'une valeur moyenne.
const DARK: f64 = 0.5;
const LIGHT: f64 = 0.6;
/// La couche de mesure reste sous le verre, à l'écart de ses coins arrondis.
const INSET: f64 = 12.0;

pub struct Watch {
    view: Retained<NSView>,
    dark: Cell<Option<bool>>,
}

define_class!(
    // SAFETY: NSObject accepte d'être héritée, et `Watcher` n'a pas de `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Watch]
    pub struct Watcher;

    unsafe impl NSObjectProtocol for Watcher {}

    impl Watcher {
        #[unsafe(method(backdropLayer:didChangeLuma:))]
        fn luma_changed(&self, _: &CALayer, luma: f64) {
            let watch = self.ivars();
            let now = is_dark(luma, watch.dark.get());
            if watch.dark.replace(Some(now)) != Some(now) {
                // SAFETY: constantes exportées par AppKit.
                let name = unsafe { if now { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua } };
                watch.view.setAppearance(NSAppearance::appearanceNamed(name).as_deref());
            }
        }
    }
);

fn is_dark(luma: f64, before: Option<bool>) -> bool {
    luma < if before == Some(true) { LIGHT } else { DARK }
}

/// Accorde l'apparence de `view` à ce qui est derrière elle. Le résultat est à garder en vie.
/// `None` si cette version de macOS ne sait pas mesurer.
pub fn watch(view: &Retained<NSView>, mtm: MainThreadMarker) -> Option<Retained<Watcher>> {
    let class = AnyClass::get(c"CABackdropLayer")?;
    let needed = [sel!(setWindowServerAware:), sel!(setTracksLuma:), sel!(setLumaUpdateRate:)];
    if !needed.iter().all(|s| class.instance_method(*s).is_some()) {
        return None;
    }
    view.setWantsLayer(true);
    let host = view.layer()?;
    let watcher = Watcher::alloc(mtm).set_ivars(Watch { view: view.clone(), dark: Cell::new(None) });
    // SAFETY: `CABackdropLayer` hérite de CALayer et connaît ces réglages, vérifiés ci-dessus.
    // Son délégué n'est pas retenu : le panneau le garde, comme la vue, jusqu'à la fin de l'app.
    unsafe {
        let watcher: Retained<Watcher> = msg_send![super(watcher), init];
        let layer: Retained<CALayer> = msg_send![class, layer];
        let all = host.bounds();
        layer.setFrame(rect(INSET, INSET, all.size.width - 2.0 * INSET, all.size.height - 2.0 * INSET));
        layer.setAutoresizingMask(
            CAAutoresizingMask::LayerWidthSizable | CAAutoresizingMask::LayerHeightSizable,
        );
        let delegate: &AnyObject = &watcher;
        let _: () = msg_send![&layer, setDelegate: delegate];
        let _: () = msg_send![&layer, setWindowServerAware: true];
        let _: () = msg_send![&layer, setLumaUpdateRate: PACE];
        let _: () = msg_send![&layer, setTracksLuma: true];
        host.insertSublayer_atIndex(&layer, 0);
        Some(watcher)
    }
}

#[cfg(test)]
mod tests {
    use super::is_dark;

    #[test]
    fn choisit_une_encre_lisible() {
        assert!(is_dark(0.0, None));
        assert!(!is_dark(1.0, None));
        // Entre les deux seuils, on garde le choix précédent.
        assert!(is_dark(0.55, Some(true)));
        assert!(!is_dark(0.55, Some(false)));
        assert!(!is_dark(0.65, Some(true)));
        assert!(is_dark(0.45, Some(false)));
    }
}
