//! Liste des playlists à cocher, et fenêtre pour relier le compte.

use crate::lang::t;
use crate::layout::rect;
use crate::library::{self, Playlist};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{ClassType, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSApplication, NSButton, NSControlStateValueOff,
    NSControlStateValueOn, NSFloatingWindowLevel, NSFont, NSLineBreakMode, NSMenu, NSMenuItem, NSTextField,
    NSView,
};
use objc2_foundation::{NSString, ns_string};

const WIDTH: f64 = 300.0;
const ROW: f64 = 24.0;

/// Où en est une playlist pour le morceau choisi.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Out,
    /// Demande en cours.
    Busy,
    /// Ajouté par Ponton : décocher le retire.
    Added,
    /// Y était déjà : Ponton n'y touche pas.
    Already,
    Failed,
}

/// Une ligne par playlist. Cocher n'y ferme pas le menu : on peut en choisir plusieurs.
pub fn fill(
    menu: &NSMenu,
    title: &str,
    playlists: Option<&[Playlist]>,
    target: &AnyObject,
    action: Sel,
    mtm: MainThreadMarker,
) -> Vec<Retained<NSButton>> {
    menu.removeAllItems();
    let note = |text: &str| {
        let item = NSMenuItem::new(mtm);
        item.setTitle(&NSString::from_str(text));
        item.setEnabled(false);
        menu.addItem(&item);
    };
    note(&format!("{}{}{}", t("Ajouter « ", "Add “"), shortened(title), t(" » à", "” to")));
    let playlists = match playlists {
        None => {
            note(t("Chargement des playlists…", "Loading playlists…"));
            return Vec::new();
        }
        Some([]) => {
            note(t("Aucune playlist à vous", "No playlist of yours"));
            return Vec::new();
        }
        Some(playlists) => playlists,
    };
    playlists
        .iter()
        .enumerate()
        .map(|(index, _)| {
            // SAFETY: la cible implémente l'action, et vit autant que l'app.
            let button = unsafe {
                NSButton::checkboxWithTitle_target_action(ns_string!(""), Some(target), Some(action), mtm)
            };
            button.setTag(index as isize);
            button.setFont(Some(&NSFont::menuFontOfSize(0.0)));
            button.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            button.setFrame(rect(14.0, 0.0, WIDTH - 28.0, ROW));
            let row = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, WIDTH, ROW));
            row.addSubview(button.as_super().as_super());
            let item = NSMenuItem::new(mtm);
            item.setView(Some(&row));
            menu.addItem(&item);
            button
        })
        .collect()
}

pub fn mark(button: &NSButton, playlist: &Playlist, mark: Mark) {
    let note = match mark {
        Mark::Out => "",
        Mark::Busy => t(" · un instant…", " · one moment…"),
        Mark::Added => t(" · ajouté", " · added"),
        Mark::Already => t(" · déjà dedans", " · already there"),
        Mark::Failed => t(" · échec, réessayez", " · failed, try again"),
    };
    let on = matches!(mark, Mark::Added | Mark::Already);
    // Le nom est raccourci avant la mention, qui doit rester lisible.
    let name = if note.is_empty() { playlist.name.clone() } else { shortened(&playlist.name) };
    button.setTitle(&NSString::from_str(&format!("{name}{note}")));
    button.setState(if on { NSControlStateValueOn } else { NSControlStateValueOff });
    button.setEnabled(!matches!(mark, Mark::Busy | Mark::Already));
}

fn shortened(text: &str) -> String {
    const MOST: usize = 24;
    if text.chars().count() <= MOST {
        return text.to_owned();
    }
    let start: String = text.chars().take(MOST - 1).collect();
    format!("{}…", start.trim_end())
}

/// Demande l'identifiant créé chez Spotify. `None` : abandon.
pub fn ask_client(before: &str, target: &AnyObject, dashboard: Sel, mtm: MainThreadMarker) -> Option<String> {
    let label = |text: &str, y: f64, height: f64| {
        let label = NSTextField::wrappingLabelWithString(&NSString::from_str(text), mtm);
        label.setSelectable(true);
        label.setFrame(rect(2.0, y, 376.0, height));
        label
    };
    let steps = t(
        "1. Ouvrez le tableau de bord de Spotify et créez une app (« Create app »).\n\
         2. Dans « Redirect URIs », ajoutez l'adresse ci-dessous.\n\
         3. Cochez « Web API », enregistrez, puis copiez ici le « Client ID ».",
        "1. Open the Spotify dashboard and create an app (“Create app”).\n\
         2. Under “Redirect URIs”, add the address below.\n\
         3. Tick “Web API”, save, then copy the “Client ID” here.",
    );
    let view = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, 380.0, 178.0));
    let field = NSTextField::textFieldWithString(&NSString::from_str(before), mtm);
    field.setPlaceholderString(Some(ns_string!("Client ID")));
    field.setFrame(rect(0.0, 0.0, 380.0, 24.0));
    // SAFETY: la cible implémente l'action, et vit autant que l'app.
    let button = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str(t("Ouvrir le tableau de bord", "Open the dashboard")),
            Some(target),
            Some(dashboard),
            mtm,
        )
    };
    button.setFrame(rect(-2.0, 36.0, 220.0, 30.0));
    let address = label(library::REDIRECT, 74.0, 20.0);
    address.setFont(Some(&NSFont::monospacedSystemFontOfSize_weight(12.0, 0.0)));
    view.addSubview(&label(steps, 98.0, 80.0));
    view.addSubview(&address);
    view.addSubview(&button);
    view.addSubview(&field);

    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(t(
        "Relier les likes et les playlists",
        "Connect likes and playlists",
    )));
    alert.setInformativeText(&NSString::from_str(t(
        "Spotify demande un identifiant personnel, gratuit avec un compte Premium. \
         Ponton n'a pas besoin du « Client secret ».",
        "Spotify requires a personal ID, free with a Premium account. \
         Ponton does not need the “Client secret”.",
    )));
    alert.setAccessoryView(Some(&view));
    alert.addButtonWithTitle(&NSString::from_str(t("Se connecter", "Connect")));
    alert.addButtonWithTitle(&NSString::from_str(t("Annuler", "Cancel")));
    // Sans icône dans le Dock, une fenêtre passée derrière le navigateur serait perdue.
    alert.window().setLevel(NSFloatingWindowLevel);
    alert.window().setInitialFirstResponder(Some(&field));
    #[allow(deprecated)]
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    loop {
        if alert.runModal() != NSAlertFirstButtonReturn {
            return None;
        }
        let client = field.stringValue().to_string().trim().to_ascii_lowercase();
        if library::is_client(&client) {
            return Some(client);
        }
        alert.setInformativeText(&NSString::from_str(t(
            "Ce n'est pas un « Client ID » : il compte 32 lettres et chiffres.",
            "That is not a “Client ID”: it has 32 letters and digits.",
        )));
    }
}
