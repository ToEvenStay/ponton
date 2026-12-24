//! Réglages, conservés par macOS dans les préférences de l'app.

use crate::layout::{Anchor, Side};
use objc2_foundation::{NSString, NSUserDefaults, ns_string};

fn flag(name: &str) -> bool {
    NSUserDefaults::standardUserDefaults().boolForKey(&NSString::from_str(name))
}

fn toggle(name: &str) {
    NSUserDefaults::standardUserDefaults().setBool_forKey(!flag(name), &NSString::from_str(name));
}

fn number(name: &str) -> usize {
    NSUserDefaults::standardUserDefaults().integerForKey(&NSString::from_str(name)).max(0) as usize
}

fn set_number(name: &str, value: usize) {
    NSUserDefaults::standardUserDefaults().setInteger_forKey(value as isize, &NSString::from_str(name));
}

/// Côté du Dock où s'amarre Spotify.
pub fn side() -> Side {
    Side::ALL[number("side").min(Side::ALL.len() - 1)]
}

pub fn set_side(index: usize) {
    set_number("side", index);
}

/// Place du panneau dans l'espace libre de ce côté.
pub fn anchor() -> Anchor {
    Anchor::ALL[number("anchor").min(Anchor::ALL.len() - 1)]
}

pub fn set_anchor(index: usize) {
    set_number("anchor", index);
}

/// Identifiant créé par l'utilisateur chez Spotify. Ce n'est pas un secret.
pub fn client() -> String {
    NSUserDefaults::standardUserDefaults()
        .stringForKey(ns_string!("client"))
        .map(|s| s.to_string())
        .unwrap_or_default()
}

pub fn set_client(client: &str) {
    // SAFETY: une chaîne est une valeur acceptée par les préférences.
    unsafe {
        NSUserDefaults::standardUserDefaults()
            .setObject_forKey(Some(&NSString::from_str(client)), ns_string!("client"));
    }
}

/// Masquer le panneau tant que Spotify est fermé.
pub fn hide_closed() -> bool {
    flag("hideClosed")
}

pub fn toggle_hide_closed() {
    toggle("hideClosed");
}
