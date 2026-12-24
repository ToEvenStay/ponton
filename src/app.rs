//! Contrôle : suivre le Dock, écouter Spotify, placer le panneau.

use crate::board::{Board, Heart};
use crate::dock::{self, Dock, Edge, contains};
use crate::lang::t;
use crate::layout::{self, Anchor, Side, grown};
use crate::library::{self, Fault, Playlist};
use crate::panel::Panel;
use crate::picker::{self, Click, Mark, Row};
use crate::shelf::Node;
use crate::spotify::{self, Command, Spotify, Status, Track};
use crate::{board, login, settings};
use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchRetained};
use objc2::rc::Retained;
use objc2::runtime::{ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSApplication, NSApplicationDelegate, NSButton, NSControlStateValueOff, NSControlStateValueOn,
    NSEvent, NSImage, NSMenu, NSMenuDelegate, NSMenuItem, NSRunningApplication, NSStatusBar, NSStatusItem,
    NSVariableStatusItemLength, NSWorkspace,
};
use objc2_core_foundation::{CGPoint, CGRect};
use objc2_foundation::{
    NSBundle, NSDistributedNotificationCenter, NSNotification, NSNotificationSuspensionBehavior, NSObject,
    NSObjectProtocol, NSString, NSTimer, NSURL, ns_string,
};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

/// Page de Ponton, où trouver la dernière version.
const WEBSITE: &str = "https://ponton.toevenstay.com";

/// Le Dock n'annonce pas ses changements : on regarde sa place à intervalles réguliers,
/// plus souvent quand il se cache et réapparaît.
const FOLLOW: f64 = 1.0;
const FOLLOW_HIDING: f64 = 0.2;
/// Le pointeur qui passe du Dock au panneau traverse l'espace entre les deux.
const REACH: f64 = 14.0;
/// Spotify annonce presque tout ; cette relecture rattrape le reste.
const REFRESH: Duration = Duration::from_secs(20);
/// Après un réglage, Spotify répond encore un instant avec l'ancienne valeur.
const SETTLE: Duration = Duration::from_millis(1500);

/// Un like posé dans Spotify même ne s'annonce pas : on revérifie de temps en temps.
const RECHECK: Duration = Duration::from_secs(60);
const RECHECK_POINTED: Duration = Duration::from_secs(5);

/// Volume demandé et pas encore transmis. Pendant un glissement, seul le dernier compte.
static WANTED_VOLUME: AtomicI32 = AtomicI32::new(-1);

thread_local! {
    /// N'existe que sur le thread principal.
    static DELEGATE: OnceCell<Retained<Delegate>> = const { OnceCell::new() };
}

#[derive(Default)]
pub struct State {
    panel: OnceCell<Panel>,
    status_item: OnceCell<Retained<NSStatusItem>>,
    menu: OnceCell<Retained<NSMenu>>,
    timer: RefCell<Option<Retained<NSTimer>>>,
    dock: Cell<Option<Dock>>,
    spotify: Cell<Option<Spotify>>,
    status: RefCell<Option<Status>>,
    refresh_at: Cell<Option<Instant>>,
    reading: Cell<bool>,
    reread: Cell<bool>,
    /// Dernier réglage du volume.
    volume_set: Cell<Option<Instant>>,
    /// Volume à retrouver quand on remet le son.
    unmuted: Cell<i32>,
    cover: RefCell<String>,
    /// Un compte est relié, pour les likes et les playlists.
    linked: Cell<bool>,
    /// Morceau dont on connaît le like, et ce like.
    heart: RefCell<(String, Heart)>,
    checking: Cell<bool>,
    checked_at: Cell<Option<Instant>>,
    /// Change à chaque clic : une vérification partie avant ne vaut plus rien.
    turn: Cell<u64>,
    /// Likes posés par Ponton, les seuls qu'il retire.
    likes: RefCell<HashSet<String>>,
    playlists: RefCell<Option<Vec<Playlist>>>,
    /// Leur ordre et leurs dossiers.
    shelf: RefCell<Vec<Node>>,
    /// Images des playlists, par adresse. `None` : demandée, pas encore arrivée.
    pictures: RefCell<HashMap<String, Option<Retained<NSImage>>>>,
    /// Morceau pour lequel la liste est ouverte : adresse et titre.
    picked: RefCell<(String, String)>,
    /// Par playlist et par morceau.
    marks: RefCell<HashMap<(String, String), Mark>>,
    picker: OnceCell<Retained<NSMenu>>,
    rows: RefCell<Vec<Row>>,
}

define_class!(
    // SAFETY: NSObject accepte d'être héritée, et `Delegate` n'a pas de `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = State]
    pub struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _: &NSNotification) {
            self.start();
        }

        /// Un écran branché, débranché ou redimensionné.
        #[unsafe(method(applicationDidChangeScreenParameters:))]
        fn screens_changed(&self, _: &NSNotification) {
            self.follow();
        }
    }

    unsafe impl NSMenuDelegate for Delegate {
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, menu: &NSMenu) {
            self.fill_menu(menu);
        }
    }

    impl Delegate {
        #[unsafe(method(tick:))]
        fn on_tick(&self, _: &NSTimer) {
            self.follow();
        }

        #[unsafe(method(playbackChanged:))]
        fn playback_changed(&self, _: &NSNotification) {
            self.refresh();
        }

        #[unsafe(method(setSide:))]
        fn set_side(&self, item: &NSMenuItem) {
            settings::set_side(item.tag().max(0) as usize);
            self.follow();
        }

        #[unsafe(method(setAnchor:))]
        fn set_anchor(&self, item: &NSMenuItem) {
            settings::set_anchor(item.tag().max(0) as usize);
            self.follow();
        }

        #[unsafe(method(toggleHideClosed:))]
        fn toggle_hide_closed(&self, _: Option<&NSObject>) {
            settings::toggle_hide_closed();
            self.follow();
        }

        #[unsafe(method(linkLibrary:))]
        fn link_library(&self, _: Option<&NSObject>) {
            self.link();
        }

        #[unsafe(method(unlinkLibrary:))]
        fn unlink_library(&self, _: Option<&NSObject>) {
            self.unlink();
        }

        #[unsafe(method(openDashboard:))]
        fn open_dashboard(&self, _: Option<&NSObject>) {
            open(library::DASHBOARD);
        }

        #[unsafe(method(togglePlaylist:))]
        fn toggle_playlist(&self, button: &NSButton) {
            self.toggle(button.tag().max(0) as usize);
        }

        #[unsafe(method(openWebsite:))]
        fn open_website(&self, _: Option<&NSObject>) {
            open(WEBSITE);
        }

        #[unsafe(method(toggleLogin:))]
        fn toggle_login(&self, _: Option<&NSObject>) {
            if let Err(message) = login::toggle() {
                self.alert(t("Réglage impossible", "Could not change this setting"), &message);
            }
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(State::default());
        // SAFETY: initialiseur de NSObject.
        unsafe { msg_send![super(this), init] }
    }

    fn start(&self) {
        let (mtm, state) = (self.mtm(), self.ivars());
        let panel = Panel::new(mtm);
        let icon = spotify::location().and_then(|url| url.path());
        panel.board.set_icon(icon.map(|path| NSWorkspace::sharedWorkspace().iconForFile(&path)));
        state.panel.set(panel).ok();
        let picker = NSMenu::new(mtm);
        picker.setAutoenablesItems(false);
        state.picker.set(picker).ok();
        state.linked.set(library::restore());
        if state.linked.get() {
            self.load_playlists();
        }

        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        menu.setDelegate(Some(ProtocolObject::from_ref(self)));
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        if let Some(button) = item.button(mtm) {
            let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                ns_string!("dock.rectangle"),
                Some(ns_string!("Ponton")),
            );
            button.setImage(image.as_deref());
        }
        item.setMenu(Some(&menu));
        state.menu.set(menu).ok();
        state.status_item.set(item).ok();

        // SAFETY: `Delegate` implémente ce sélecteur et vit autant que l'app.
        unsafe {
            NSDistributedNotificationCenter::defaultCenter()
                .addObserver_selector_name_object_suspensionBehavior(
                    self,
                    sel!(playbackChanged:),
                    Some(&NSString::from_str(spotify::CHANGED)),
                    None,
                    NSNotificationSuspensionBehavior::DeliverImmediately,
                );
        }
        self.follow();
    }

    /// Recale tout sur l'état du Dock et de Spotify.
    fn follow(&self) {
        let state = self.ivars();
        self.pace(if dock::auto_hides() { FOLLOW_HIDING } else { FOLLOW });

        let spotify = Spotify::running();
        if state.spotify.replace(spotify) != spotify {
            state.refresh_at.set(None);
        }
        if spotify.is_none() && *state.status.borrow() != Some(Status::Closed) {
            self.set_status(Status::Closed);
        }
        let Some(panel) = state.panel.get() else { return };
        let pointer = NSEvent::mouseLocation();
        let before = state.dock.get();
        let dock = match (dock::read(self.mtm()), before) {
            // Le Dock se cache dès qu'on le quitte, même pour venir sur le panneau : on l'attend.
            (None, Some(before)) if panel.frame().is_some_and(|f| contains(&grown(&f, REACH), pointer)) => {
                Some(before)
            }
            // Sous le pointeur, les icônes grossissent et le Dock ondule : on ne danse pas avec lui.
            (Some(now), Some(before))
                if now.edge == before.edge && dock::magnifies() && contains(&now.frame, pointer) =>
            {
                Some(before)
            }
            (now, _) => now,
        };
        state.dock.set(dock);
        self.place();

        // Spotify vient d'ouvrir et ne répond pas encore : on redemande à chaque passage.
        let waiting = matches!(&*state.status.borrow(), None | Some(Status::Closed));
        let due = state.refresh_at.get().is_none_or(|at| Instant::now() >= at);
        if waiting || (due && panel.frame().is_some()) {
            self.refresh();
        }
        panel.board.advance();
    }

    fn place(&self) {
        let state = self.ivars();
        let Some(panel) = state.panel.get() else { return };
        let status = state.status.borrow();
        // Au démarrage, on attend de savoir quoi montrer.
        let wanted = match &*status {
            None => false,
            Some(Status::Closed) => !settings::hide_closed(),
            _ => true,
        };
        let playable = matches!(&*status, Some(Status::Ready(_)));
        let place = state.dock.get().filter(|_| wanted).and_then(|dock| {
            layout::moor(&dock, settings::side(), settings::anchor(), playable, state.linked.get())
        });
        match place {
            Some((frame, layout)) => {
                panel.board.set_layout(layout);
                panel.show(frame);
            }
            None => panel.hide(),
        }
    }

    /// Règle la cadence du suivi.
    fn pace(&self, interval: f64) {
        let mut timer = self.ivars().timer.borrow_mut();
        if timer.as_ref().is_some_and(|t| t.timeInterval() == interval) {
            return;
        }
        if let Some(old) = timer.take() {
            old.invalidate();
        }
        // SAFETY: `Delegate` implémente ce sélecteur et vit autant que l'app.
        let new = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
                interval,
                self,
                sel!(tick:),
                None,
                true,
            )
        };
        // macOS regroupe alors ce réveil avec d'autres, pour ménager la batterie.
        new.setTolerance(interval / 5.0);
        *timer = Some(new);
    }

    /// Relit l'état de Spotify, hors du thread principal.
    fn refresh(&self) {
        let state = self.ivars();
        let Some(spotify) = state.spotify.get() else { return };
        // Une seule lecture à la fois ; ce qui change pendant qu'elle court en demande une autre.
        if state.reading.replace(true) {
            state.reread.set(true);
            return;
        }
        state.refresh_at.set(Some(Instant::now() + REFRESH));
        reads().exec_async(move || {
            let status = spotify.status();
            on_main(move |app| {
                // Fermé entre-temps, ou trop occupé pour répondre : on garde ce qu'on sait.
                if let Some(status) = status.filter(|_| app.ivars().spotify.get() == Some(spotify)) {
                    app.set_status(status);
                }
                app.ivars().reading.set(false);
                if app.ivars().reread.take() {
                    app.refresh();
                }
            });
        });
    }

    fn set_status(&self, mut status: Status) {
        let state = self.ivars();
        if let Status::Ready(track) = &mut status {
            if let Some(volume) = self.volume().filter(|_| recent(&state.volume_set)) {
                track.volume = volume;
            }
            self.load_cover(&track.cover);
        }
        let playing = matches!(&status, Status::Ready(track) if track.playing);
        state.status.replace(Some(status));
        self.redraw();
        self.check(if playing { RECHECK } else { Duration::MAX });
    }

    fn redraw(&self) {
        let state = self.ivars();
        if let (Some(panel), Some(status)) = (state.panel.get(), state.status.borrow().clone()) {
            panel.board.set_status(status);
        }
        self.place();
    }

    fn volume(&self) -> Option<i32> {
        match &*self.ivars().status.borrow() {
            Some(Status::Ready(track)) => Some(track.volume),
            _ => None,
        }
    }

    /// Montre tout de suite l'effet d'une commande, sans attendre que Spotify le confirme.
    fn expect(&self, change: impl FnOnce(&mut Track)) {
        if let Some(Status::Ready(track)) = &mut *self.ivars().status.borrow_mut() {
            change(track);
        }
        self.redraw();
    }

    fn load_cover(&self, address: &str) {
        let state = self.ivars();
        if *state.cover.borrow() == address {
            return;
        }
        state.cover.replace(address.to_owned());
        let address = address.to_owned();
        if address.is_empty() {
            self.show_cover(None);
            return;
        }
        // La pochette précédente reste jusqu'à l'arrivée de la suivante : pas de clignotement.
        covers().exec_async(move || {
            let data = spotify::cover(&address);
            on_main(move |app| {
                let state = app.ivars();
                if *state.cover.borrow() != address {
                    return;
                }
                if data.is_none() {
                    // Réseau absent : la prochaine lecture de Spotify réessaiera.
                    state.cover.replace(String::new());
                }
                app.show_cover(data.as_deref());
            });
        });
    }

    fn show_cover(&self, data: Option<&[u8]>) {
        if let Some(panel) = self.ivars().panel.get() {
            panel.board.set_cover(data.and_then(board::decode));
        }
    }

    /// S'adresse à Spotify hors du thread principal, puis relit son état.
    fn tell(&self, work: impl FnOnce(Spotify) + Send + 'static) {
        let Some(spotify) = self.ivars().spotify.get() else { return };
        commands().exec_async(move || {
            work(spotify);
            on_main(|app| app.refresh());
        });
    }

    fn set_volume(&self, volume: i32) {
        let state = self.ivars();
        if self.volume().is_none_or(|now| now == volume) {
            return;
        }
        state.volume_set.set(Some(Instant::now()));
        self.expect(|track| track.volume = volume);
        let Some(spotify) = state.spotify.get() else { return };
        // Une demande attend déjà son tour : elle emportera cette valeur.
        if WANTED_VOLUME.swap(volume, Ordering::AcqRel) < 0 {
            commands().exec_async(move || {
                let volume = WANTED_VOLUME.swap(-1, Ordering::AcqRel);
                if volume >= 0 {
                    spotify.set_volume(volume);
                }
            });
        }
    }

    // --- Likes et playlists ---

    /// Adresse et titre du morceau en cours.
    fn track(&self) -> Option<(String, String)> {
        match &*self.ivars().status.borrow() {
            Some(Status::Ready(track)) => Some((track.uri.clone(), track.title.clone())),
            _ => None,
        }
    }

    fn set_heart(&self, uri: &str, heart: Heart) {
        self.ivars().heart.replace((uri.to_owned(), heart));
        if let Some(panel) = self.ivars().panel.get() {
            panel.board.set_heart(heart);
        }
    }

    fn notice(&self, text: &str) {
        if let Some(panel) = self.ivars().panel.get() {
            panel.board.notice(text);
        }
    }

    /// Demande si le morceau en cours est liké, sauf si on le sait depuis moins de `age`.
    fn check(&self, age: Duration) {
        let state = self.ivars();
        let Some((uri, _)) = self.track().filter(|_| state.linked.get()) else { return };
        let (known, heart) = state.heart.borrow().clone();
        if heart == Heart::Expired {
            return;
        }
        if known != uri {
            let new = if library::is_track(&uri) { Heart::Unknown } else { Heart::Nothing };
            self.set_heart(&uri, new);
        } else if state.checked_at.get().is_some_and(|at| at.elapsed() < age.min(RECHECK))
            || (heart != Heart::Unknown && age == Duration::MAX)
        {
            return;
        }
        // Une seule à la fois ; si le morceau change entre-temps, une autre suit.
        if !library::is_track(&uri) || state.checking.replace(true) {
            return;
        }
        state.checked_at.set(Some(Instant::now()));
        let turn = state.turn.get();
        web().exec_async(move || {
            let answer = library::liked(&uri);
            on_main(move |app| {
                let state = app.ivars();
                state.checking.set(false);
                if app.track().is_none_or(|(now, _)| now != uri) {
                    app.check(Duration::ZERO);
                } else if turn == state.turn.get() {
                    match answer {
                        Ok(true) => app.set_heart(&uri, Heart::On),
                        Ok(false) => {
                            state.likes.borrow_mut().remove(&uri);
                            app.set_heart(&uri, Heart::Off);
                        }
                        Err(Fault::Expired) => app.expire(),
                        Err(_) => {}
                    }
                }
            });
        });
    }

    /// Like le morceau en cours. Un nouveau clic annule, mais jamais un like qui existait déjà.
    fn like(&self) {
        let state = self.ivars();
        let Some((uri, _)) = self.track() else { return };
        let (known, heart) = state.heart.borrow().clone();
        let on = match heart {
            Heart::Expired => return self.link(),
            Heart::Off if known == uri => true,
            Heart::On if known == uri && state.likes.borrow().contains(&uri) => false,
            Heart::On if known == uri => {
                return self.notice(t("Déjà dans vos titres likés", "Already in Liked Songs"));
            }
            _ => return self.check(Duration::ZERO),
        };
        state.turn.set(state.turn.get() + 1);
        self.set_like(&uri, on);
        self.notice(if on {
            t("Ajouté aux titres likés", "Added to Liked Songs")
        } else {
            t("Retiré des titres likés", "Removed from Liked Songs")
        });
        web().exec_async(move || {
            if let Err(fault) = library::like(&uri, on) {
                on_main(move |app| {
                    app.set_like(&uri, !on);
                    app.fail(fault);
                });
            }
        });
    }

    fn set_like(&self, uri: &str, on: bool) {
        let mut likes = self.ivars().likes.borrow_mut();
        if on {
            likes.insert(uri.to_owned());
        } else {
            likes.remove(uri);
        }
        if self.track().is_some_and(|(now, _)| now == uri) {
            self.set_heart(uri, if on { Heart::On } else { Heart::Off });
        }
    }

    fn fail(&self, fault: Fault) {
        match fault {
            Fault::Expired => self.expire(),
            Fault::Busy => self.notice(t("Spotify demande d'attendre", "Spotify asks to wait")),
            _ => self.notice(t("Spotify ne répond pas", "Spotify is not responding")),
        }
    }

    /// L'accord donné à Ponton ne vaut plus : le bouton du like propose de relier.
    fn expire(&self) {
        if !self.ivars().linked.get() {
            return;
        }
        let uri = self.track().map(|(uri, _)| uri).unwrap_or_default();
        self.set_heart(&uri, Heart::Expired);
        self.notice(t("Compte à relier de nouveau", "Connect your account again"));
    }

    /// Ouvre la liste des playlists au-dessus de son bouton.
    fn pick(&self, board: &Board, area: CGRect) {
        let state = self.ivars();
        if state.heart.borrow().1 == Heart::Expired {
            return self.link();
        }
        let (Some(menu), Some(track)) = (state.picker.get(), self.track()) else { return };
        if !library::is_track(&track.0) {
            return;
        }
        // Ce qu'on savait a pu changer dans Spotify, sauf nos propres ajouts.
        state
            .marks
            .borrow_mut()
            .retain(|(_, uri), mark| *uri != track.0 || matches!(mark, Mark::Added | Mark::Busy));
        state.picked.replace(track);
        self.list();
        self.load_playlists();
        // Un menu qui descend à la hauteur du Dock y serait coupé : il s'arrête au-dessus.
        let bottom =
            if state.dock.get().is_some_and(|d| d.edge != Edge::Bottom) { area.origin.y } else { 0.0 };
        let above = CGPoint::new(area.origin.x, bottom - menu.size().height - 8.0);
        menu.popUpMenuPositioningItem_atLocation_inView(None, above, Some(board));
        state.rows.borrow_mut().clear();
        state.picked.replace(Default::default());
    }

    fn load_playlists(&self) {
        let uri = self.ivars().picked.borrow().0.clone();
        web().exec_async(move || {
            let answer = library::playlists(&uri);
            on_main(move |app| {
                let state = app.ivars();
                let (lists, shelf) = match answer {
                    Ok(all) => all,
                    Err(Fault::Expired) => return app.expire(),
                    // L'ouverture suivante de la liste réessaiera.
                    Err(fault) if !uri.is_empty() => return app.fail(fault),
                    Err(_) => return,
                };
                let mut marks = state.marks.borrow_mut();
                for list in lists.iter().filter(|_| !uri.is_empty()) {
                    let key = (list.id.clone(), uri.clone());
                    match (list.has, marks.get(&key)) {
                        (Some(true), None) => _ = marks.insert(key, Mark::Already),
                        (Some(false), Some(Mark::Added)) => _ = marks.remove(&key),
                        _ => {}
                    }
                }
                drop(marks);
                let same = |old: &Vec<Playlist>| {
                    old.len() == lists.len()
                        && old.iter().zip(&lists).all(|(a, b)| a.id == b.id && a.name == b.name)
                        && *state.shelf.borrow() == shelf
                };
                let kept = state.playlists.borrow().as_ref().is_some_and(same);
                state.shelf.replace(shelf);
                app.load_pictures(&lists);
                state.playlists.replace(Some(lists));
                if state.picked.borrow().0.is_empty() {
                    return;
                }
                if kept { app.mark() } else { app.list() }
            });
        });
    }

    /// Télécharge les images qui manquent, une à une.
    fn load_pictures(&self, lists: &[Playlist]) {
        for list in lists.iter().filter(|l| !l.image.is_empty()) {
            let mut pictures = self.ivars().pictures.borrow_mut();
            if pictures.contains_key(&list.image) {
                continue;
            }
            pictures.insert(list.image.clone(), None);
            let address = list.image.clone();
            thumbnails().exec_async(move || {
                let data = spotify::cover(&address);
                on_main(move |app| {
                    let picture = data.and_then(|data| board::thumbnail(&data, picker::PICTURE));
                    let mut pictures = app.ivars().pictures.borrow_mut();
                    if picture.is_some() {
                        pictures.insert(address, picture);
                    } else {
                        // Réessayée à la prochaine ouverture de la liste.
                        pictures.remove(&address);
                    }
                    drop(pictures);
                    app.mark();
                });
            });
        }
    }

    /// Refait les lignes de la liste.
    fn list(&self) {
        let state = self.ivars();
        let Some(menu) = state.picker.get() else { return };
        let title = state.picked.borrow().1.clone();
        let rows = picker::fill(
            menu,
            &title,
            state.playlists.borrow().as_deref(),
            &state.shelf.borrow(),
            Click { target: self, action: sel!(togglePlaylist:) },
            self.mtm(),
        );
        state.rows.replace(rows);
        self.mark();
    }

    /// Remet les coches à jour.
    fn mark(&self) {
        let state = self.ivars();
        let (playlists, marks, picked) =
            (state.playlists.borrow(), state.marks.borrow(), state.picked.borrow());
        let pictures = state.pictures.borrow();
        for row in &*state.rows.borrow() {
            let Some(playlist) = playlists.as_ref().and_then(|all| all.get(row.index)) else { continue };
            if let Some(Some(picture)) = pictures.get(&playlist.image) {
                row.show(picture);
            }
            let mark = marks.get(&(playlist.id.clone(), picked.0.clone()));
            picker::mark(row, playlist, mark.copied().unwrap_or(Mark::Out));
        }
    }

    /// Ajoute le morceau à la playlist cochée, ou retire ce que Ponton vient d'y ajouter.
    fn toggle(&self, index: usize) {
        let state = self.ivars();
        let uri = state.picked.borrow().0.clone();
        let id = state.playlists.borrow().as_ref().and_then(|all| all.get(index).map(|p| p.id.clone()));
        let Some(id) = id.filter(|_| !uri.is_empty()) else { return };
        let key = (id, uri);
        let before = state.marks.borrow().get(&key).copied().unwrap_or(Mark::Out);
        if !matches!(before, Mark::Out | Mark::Added | Mark::Failed) {
            return self.mark();
        }
        state.marks.borrow_mut().insert(key.clone(), Mark::Busy);
        self.mark();
        web().exec_async(move || {
            let (after, fault) = if before == Mark::Added {
                match library::remove(&key.0, &key.1) {
                    Ok(()) => (Mark::Out, None),
                    Err(fault) => (Mark::Added, Some(fault)),
                }
            } else {
                match library::add(&key.0, &key.1) {
                    Ok(true) => (Mark::Added, None),
                    Ok(false) => (Mark::Already, None),
                    Err(fault) => (Mark::Failed, Some(fault)),
                }
            };
            on_main(move |app| {
                app.ivars().marks.borrow_mut().insert(key, after);
                app.mark();
                if let Some(fault) = fault {
                    app.fail(fault);
                }
            });
        });
    }

    /// Relie un compte : l'identifiant d'abord, puis l'accord dans le navigateur.
    fn link(&self) {
        let before = settings::client();
        let Some(client) = picker::ask_client(&before, self, sel!(openDashboard:), self.mtm()) else {
            return;
        };
        settings::set_client(&client);
        let page = format!(
            "<!doctype html><meta charset=utf-8><title>Ponton</title>\
             <body style=\"font:18px system-ui;margin:20vh auto;max-width:26em;text-align:center\">{}",
            t(
                "Ponton a reçu la réponse de Spotify. Vous pouvez fermer cette page.",
                "Ponton got Spotify's answer. You can close this page."
            )
        );
        std::thread::spawn(move || {
            let answer = library::link(&client, &page, |address| on_main(move |_| open(&address)));
            on_main(move |app| match answer {
                Ok(()) => app.connected(),
                Err(Fault::Replaced) => {}
                Err(Fault::Declined) => app.notice(t("Compte non relié", "Account not connected")),
                Err(_) => app.alert(
                    t("Le compte n'a pas pu être relié", "The account could not be connected"),
                    t(
                        "Vérifiez le « Client ID » et la connexion, puis réessayez.",
                        "Check the “Client ID” and your connection, then try again.",
                    ),
                ),
            });
        });
    }

    fn connected(&self) {
        let state = self.ivars();
        state.linked.set(true);
        state.checked_at.set(None);
        state.playlists.replace(None);
        self.set_heart("", Heart::Unknown);
        self.place();
        self.notice(t("Likes et playlists reliés", "Likes and playlists connected"));
        self.check(Duration::ZERO);
        self.load_playlists();
    }

    fn unlink(&self) {
        let state = self.ivars();
        state.linked.set(false);
        state.playlists.replace(None);
        state.marks.borrow_mut().clear();
        state.likes.borrow_mut().clear();
        self.set_heart("", Heart::Unknown);
        self.place();
        web().exec_async(library::forget);
    }

    fn alert(&self, title: &str, message: &str) {
        let alert = NSAlert::new(self.mtm());
        alert.setMessageText(&NSString::from_str(title));
        alert.setInformativeText(&NSString::from_str(message));
        alert.runModal();
    }

    fn fill_menu(&self, menu: &NSMenu) {
        let mtm = self.mtm();
        menu.removeAllItems();
        let add = |title: &str, selector: Sel, on: bool| {
            let item = self.item(title, selector);
            item.setState(if on { NSControlStateValueOn } else { NSControlStateValueOff });
            menu.addItem(&item);
            item
        };
        let note = |text: &str| {
            let item = NSMenuItem::new(mtm);
            item.setTitle(&NSString::from_str(text));
            item.setEnabled(false);
            menu.addItem(&item);
        };
        let dock = self.ivars().dock.get();
        if !dock::supported() {
            note(t(
                "Cette version de macOS ne dit plus où est le Dock",
                "This macOS version no longer locates the Dock",
            ));
            menu.addItem(&NSMenuItem::separatorItem(mtm));
        } else if let Some(dock) = dock
            && layout::moor(&dock, settings::side(), settings::anchor(), true, false).is_none()
        {
            note(t("Pas assez de place de ce côté du Dock", "Not enough room on this side of the Dock"));
            menu.addItem(&NSMenuItem::separatorItem(mtm));
        }

        let upright = dock.is_some_and(|d| d.edge != Edge::Bottom);
        let sides = if upright {
            [t("Au-dessus du Dock", "Above the Dock"), t("En dessous du Dock", "Below the Dock")]
        } else {
            [t("À gauche du Dock", "Left of the Dock"), t("À droite du Dock", "Right of the Dock")]
        };
        note("Spotify");
        for (index, (side, name)) in Side::ALL.into_iter().zip(sides).enumerate() {
            add(name, sel!(setSide:), settings::side() == side).setTag(index as isize);
        }
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let anchors = [
            t("Contre le Dock", "Next to the Dock"),
            t("Au milieu de l'espace libre", "In the middle of the free space"),
            t("Au bord de l'écran", "At the edge of the screen"),
        ];
        for (index, (anchor, name)) in Anchor::ALL.into_iter().zip(anchors).enumerate() {
            add(name, sel!(setAnchor:), settings::anchor() == anchor).setTag(index as isize);
        }
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let hide = t("Masquer quand Spotify est fermé", "Hide when Spotify is closed");
        add(hide, sel!(toggleHideClosed:), settings::hide_closed());
        add(t("Ouvrir au démarrage du Mac", "Open at login"), sel!(toggleLogin:), login::enabled());
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let expired = self.ivars().heart.borrow().1 == Heart::Expired;
        if !self.ivars().linked.get() || expired {
            let link = t("Relier les likes et les playlists…", "Connect likes and playlists…");
            add(link, sel!(linkLibrary:), false);
        }
        if self.ivars().linked.get() {
            let unlink = t("Délier les likes et les playlists", "Disconnect likes and playlists");
            add(unlink, sel!(unlinkLibrary:), false);
        }
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        add(t("Site et mises à jour", "Website and updates"), sel!(openWebsite:), false);
        let quit = add(t("Quitter Ponton", "Quit Ponton"), sel!(terminate:), false);
        // SAFETY: sans cible, l'action remonte jusqu'à l'application, qui l'implémente.
        unsafe { quit.setTarget(None) };
        quit.setKeyEquivalent(ns_string!("q"));
    }

    fn item(&self, title: &str, selector: Sel) -> Retained<NSMenuItem> {
        // SAFETY: `Delegate` implémente les actions passées, et vit autant que l'app.
        unsafe {
            let item = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(self.mtm()),
                &NSString::from_str(title),
                Some(selector),
                ns_string!(""),
            );
            item.setTarget(Some(self));
            item
        }
    }
}

pub fn main_thread() -> MainThreadMarker {
    MainThreadMarker::new().expect("l'interface démarre sur le thread principal")
}

pub fn run() {
    if already_running() {
        return;
    }
    let mtm = main_thread();
    let app = NSApplication::sharedApplication(mtm);
    app.setMainMenu(Some(&edit_menu(mtm)));
    let delegate = Delegate::new(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    DELEGATE.with(|d| d.set(delegate).ok());
    app.run();
}

/// Jamais affiché, mais sans lui ⌘V ne marche pas dans la fenêtre qui demande l'identifiant.
fn edit_menu(mtm: MainThreadMarker) -> Retained<NSMenu> {
    let edit = NSMenu::new(mtm);
    let actions = [("x", sel!(cut:)), ("c", sel!(copy:)), ("v", sel!(paste:)), ("a", sel!(selectAll:))];
    for (key, action) in actions {
        // SAFETY: sans cible, l'action va au champ de texte actif, qui l'implémente.
        unsafe {
            edit.addItemWithTitle_action_keyEquivalent(ns_string!(""), Some(action), &NSString::from_str(key))
        };
    }
    let (bar, item) = (NSMenu::new(mtm), NSMenuItem::new(mtm));
    item.setSubmenu(Some(&edit));
    bar.addItem(&item);
    bar
}

/// Le pointeur arrive sur le panneau : le volume ou le like ont pu changer dans Spotify, qui ne
/// l'annonce pas.
pub fn refresh() {
    with_app(|app| {
        app.refresh();
        app.check(RECHECK_POINTED);
    });
}

pub fn like() {
    with_app(Delegate::like);
}

pub fn pick(board: &Board, area: CGRect) {
    with_app(|app| app.pick(board, area));
}

/// Menu du clic droit, le même que dans la barre des menus.
pub fn menu() -> Option<Retained<NSMenu>> {
    DELEGATE.with(|d| d.get()?.ivars().menu.get().cloned())
}

pub fn play(command: Command) {
    with_app(|app| {
        if command == Command::Toggle {
            app.expect(|track| {
                track.position = track.position_now();
                track.read_at = Instant::now();
                track.playing = !track.playing;
            });
        }
        app.tell(move |s| s.send(command));
    });
}

pub fn set_volume(volume: i32) {
    with_app(|app| app.set_volume(volume));
}

/// Coupe le son, ou le remet comme il était.
pub fn mute(volume: i32) {
    with_app(|app| {
        let unmuted = &app.ivars().unmuted;
        let wanted = if volume > 0 { 0 } else { Some(unmuted.get()).filter(|v| *v > 0).unwrap_or(50) };
        if volume > 0 {
            unmuted.set(volume);
        }
        app.set_volume(wanted);
    });
}

pub fn seek(seconds: f64) {
    with_app(|app| {
        app.expect(|track| {
            track.position = seconds;
            track.read_at = Instant::now();
        });
        app.tell(move |s| s.seek(seconds));
    });
}

pub fn open_spotify() {
    spotify::open();
}

/// Demande à macOS le droit de piloter Spotify.
pub fn connect() {
    with_app(|app| app.tell(|s| s.ask()));
}

pub fn open_automation_settings() {
    open("x-apple.systempreferences:com.apple.preference.security?Privacy_Automation");
}

fn open(address: &str) {
    if let Some(url) = NSURL::URLWithString(&NSString::from_str(address)) {
        NSWorkspace::sharedWorkspace().openURL(&url);
    }
}

fn recent(at: &Cell<Option<Instant>>) -> bool {
    at.get().is_some_and(|at| at.elapsed() < SETTLE)
}

fn with_app(work: impl FnOnce(&Delegate)) {
    DELEGATE.with(|d| {
        if let Some(app) = d.get() {
            work(app);
        }
    });
}

fn on_main(work: impl FnOnce(&Delegate) + Send + 'static) {
    DispatchQueue::main().exec_async(move || with_app(work));
}

fn queue(place: &'static OnceLock<DispatchRetained<DispatchQueue>>, name: &str) -> &'static DispatchQueue {
    place.get_or_init(|| DispatchQueue::new(name, DispatchQueueAttr::SERIAL))
}

fn reads() -> &'static DispatchQueue {
    static QUEUE: OnceLock<DispatchRetained<DispatchQueue>> = OnceLock::new();
    queue(&QUEUE, "com.toevenstay.ponton.reads")
}

/// Commandes à part : la première attend que l'utilisateur réponde à macOS.
fn commands() -> &'static DispatchQueue {
    static QUEUE: OnceLock<DispatchRetained<DispatchQueue>> = OnceLock::new();
    queue(&QUEUE, "com.toevenstay.ponton.commands")
}

/// Images des playlists : elles ne doivent pas retarder la pochette.
fn thumbnails() -> &'static DispatchQueue {
    static QUEUE: OnceLock<DispatchRetained<DispatchQueue>> = OnceLock::new();
    queue(&QUEUE, "com.toevenstay.ponton.thumbnails")
}

/// Likes et playlists, l'un après l'autre.
fn web() -> &'static DispatchQueue {
    static QUEUE: OnceLock<DispatchRetained<DispatchQueue>> = OnceLock::new();
    queue(&QUEUE, "com.toevenstay.ponton.web")
}

/// Pochettes à part : le réseau peut traîner.
fn covers() -> &'static DispatchQueue {
    static QUEUE: OnceLock<DispatchRetained<DispatchQueue>> = OnceLock::new();
    queue(&QUEUE, "com.toevenstay.ponton.covers")
}

/// Deux Ponton à la fois se superposeraient : le second s'efface.
fn already_running() -> bool {
    let Some(own) = NSBundle::mainBundle().bundleIdentifier() else { return false };
    let mine = std::process::id() as i32;
    let all = NSRunningApplication::runningApplicationsWithBundleIdentifier(&own);
    all.iter().any(|a| a.processIdentifier() != mine && !a.isTerminated())
}
