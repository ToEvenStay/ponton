//! Contrôle : suivre le Dock, écouter Spotify, placer le panneau.

use crate::dock::{self, Dock, Edge, contains};
use crate::lang::t;
use crate::layout::{self, Anchor, Side, grown};
use crate::panel::Panel;
use crate::spotify::{self, Command, Spotify, Status, Track};
use crate::{board, login, settings};
use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchRetained};
use objc2::rc::Retained;
use objc2::runtime::{ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSApplication, NSApplicationDelegate, NSControlStateValueOff, NSControlStateValueOn, NSEvent,
    NSImage, NSMenu, NSMenuDelegate, NSMenuItem, NSRunningApplication, NSStatusBar, NSStatusItem,
    NSVariableStatusItemLength, NSWorkspace,
};
use objc2_foundation::{
    NSBundle, NSDistributedNotificationCenter, NSNotification, NSNotificationSuspensionBehavior, NSObject,
    NSObjectProtocol, NSString, NSTimer, NSURL, ns_string,
};
use std::cell::{Cell, OnceCell, RefCell};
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

        #[unsafe(method(openWebsite:))]
        fn open_website(&self, _: Option<&NSObject>) {
            open(WEBSITE);
        }

        #[unsafe(method(toggleLogin:))]
        fn toggle_login(&self, _: Option<&NSObject>) {
            if let Err(message) = login::toggle() {
                let alert = NSAlert::new(self.mtm());
                alert.setMessageText(&NSString::from_str(t("Réglage impossible", "Could not change this setting")));
                alert.setInformativeText(&NSString::from_str(&message));
                alert.runModal();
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
        let place = state
            .dock
            .get()
            .filter(|_| wanted)
            .and_then(|dock| layout::moor(&dock, settings::side(), settings::anchor(), playable));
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
        state.status.replace(Some(status));
        self.redraw();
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
            && layout::moor(&dock, settings::side(), settings::anchor(), true).is_none()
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
    let delegate = Delegate::new(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    DELEGATE.with(|d| d.set(delegate).ok());
    app.run();
}

/// Le pointeur arrive sur le panneau : le volume a pu changer dans Spotify, qui ne l'annonce pas.
pub fn refresh() {
    with_app(Delegate::refresh);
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
