//! Vue qui dessine le lecteur et reçoit les clics.

use crate::app;
use crate::dock::{center, contains};
use crate::lang::t;
use crate::layout::{Layout, grown, rect};
use crate::spotify::{Command, Status, Track};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBezierPath, NSColor, NSCompositingOperation, NSEvent, NSFont, NSFontAttributeName, NSFontWeightMedium,
    NSFontWeightRegular, NSFontWeightSemibold, NSForegroundColorAttributeName, NSGraphicsContext, NSImage,
    NSImageSymbolConfiguration, NSLineBreakMode, NSMenu, NSMutableParagraphStyle,
    NSParagraphStyleAttributeName, NSStringDrawing, NSTrackingArea, NSTrackingAreaOptions, NSView,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSArray, NSAttributedStringKey, NSDictionary, NSObjectProtocol, NSString};
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

/// Zone sensible autour d'une barre fine.
const GRIP: f64 = 9.0;
/// Durée d'affichage du volume réglé à la molette, quand sa barre n'a pas la place.
const FLASH: Duration = Duration::from_millis(1200);
/// Un message se lit plus lentement qu'un nombre.
const NOTICE: Duration = Duration::from_millis(2500);

/// Le morceau en cours est-il dans les titres likés ?
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Heart {
    /// Pas encore vérifié.
    #[default]
    Unknown,
    /// Publicité, podcast ou fichier local : rien à liker.
    Nothing,
    Off,
    On,
    /// Le compte est à relier de nouveau.
    Expired,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Target {
    /// Pochette et titre : ouvre Spotify. Sans lecture possible, tout le panneau.
    Open,
    Key(Command),
    Mute,
    Volume,
    Progress,
    Like,
    List,
}

#[derive(Default)]
pub struct Model {
    layout: RefCell<Layout>,
    status: RefCell<Option<Status>>,
    cover: RefCell<Option<Retained<NSImage>>>,
    icon: RefCell<Option<Retained<NSImage>>>,
    pointed: Cell<Option<Target>>,
    pressed: Cell<Option<Target>>,
    /// Avancement choisi en faisant glisser la barre, de 0 à 1.
    seeking: Cell<Option<f64>>,
    /// Reste d'un mouvement de molette trop petit pour changer le volume.
    scrolled: Cell<f64>,
    flash: Cell<Option<Instant>>,
    /// Message passager, à la place de l'artiste.
    notice: RefCell<Option<(String, Instant)>>,
    heart: Cell<Heart>,
}

define_class!(
    // SAFETY: NSView accepte d'être héritée, et `Board` n'a pas de `Drop`.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Model]
    pub struct Board;

    unsafe impl NSObjectProtocol for Board {}

    impl Board {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        /// Le premier clic agit, alors que Ponton n'est jamais l'app active.
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _: CGRect) {
            self.draw();
        }

        /// Le fond a changé de luminosité : l'encre change avec lui.
        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance_changed(&self) {
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, event: &NSEvent) {
            self.point_at(self.target(self.place(event)));
            app::refresh();
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            self.point_at(self.target(self.place(event)));
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _: &NSEvent) {
            self.point_at(None);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let point = self.place(event);
            self.ivars().pressed.set(self.target(point));
            self.slide(point);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            self.slide(self.place(event));
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            let model = self.ivars();
            let pressed = model.pressed.take();
            if let Some(part) = model.seeking.take() {
                self.seek(part);
            } else if pressed.is_some() && pressed == self.target(self.place(event)) {
                self.act(pressed);
            }
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            self.scroll(event);
        }

        #[unsafe(method_id(menuForEvent:))]
        fn menu_for_event(&self, _: &NSEvent) -> Option<Retained<NSMenu>> {
            app::menu()
        }
    }
);

impl Board {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Model::default());
        // SAFETY: initialiseur désigné de NSView, puis zone suivie par la vue elle-même.
        unsafe {
            let this: Retained<Self> = msg_send![super(this), initWithFrame: rect(0.0, 0.0, 10.0, 10.0)];
            let options = NSTrackingAreaOptions::MouseEnteredAndExited
                | NSTrackingAreaOptions::MouseMoved
                | NSTrackingAreaOptions::ActiveAlways
                | NSTrackingAreaOptions::InVisibleRect;
            let area = NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                CGRect::ZERO,
                options,
                Some(&this),
                None,
            );
            this.addTrackingArea(&area);
            this
        }
    }

    pub fn set_layout(&self, layout: Layout) {
        if *self.ivars().layout.borrow() != layout {
            self.ivars().layout.replace(layout);
            self.setNeedsDisplay(true);
        }
    }

    pub fn set_status(&self, status: Status) {
        self.ivars().status.replace(Some(status));
        self.setNeedsDisplay(true);
    }

    pub fn set_cover(&self, cover: Option<Retained<NSImage>>) {
        self.ivars().cover.replace(cover);
        self.setNeedsDisplay(true);
    }

    pub fn set_heart(&self, heart: Heart) {
        if self.ivars().heart.replace(heart) != heart {
            self.setNeedsDisplay(true);
        }
    }

    pub fn notice(&self, text: &str) {
        self.ivars().notice.replace(Some((text.to_owned(), Instant::now())));
        self.setNeedsDisplay(true);
    }

    /// Icône de Spotify, quand il n'y a pas de pochette à montrer.
    pub fn set_icon(&self, icon: Option<Retained<NSImage>>) {
        self.ivars().icon.replace(icon);
        self.setNeedsDisplay(true);
    }

    /// Fait avancer la barre de progression.
    pub fn advance(&self) {
        let model = self.ivars();
        if model.flash.get().is_some_and(|since| since.elapsed() >= FLASH) {
            model.flash.set(None);
            self.setNeedsDisplay(true);
        }
        if model.notice.borrow().as_ref().is_some_and(|(_, since)| since.elapsed() >= NOTICE) {
            model.notice.replace(None);
            self.setNeedsDisplay(true);
        }
        let playing = matches!(&*model.status.borrow(), Some(Status::Ready(track)) if track.playing);
        if let Some(bar) = model.layout.borrow().progress.filter(|_| playing) {
            self.setNeedsDisplayInRect(grown(&bar, GRIP));
        }
    }

    fn act(&self, target: Option<Target>) {
        let status = self.ivars().status.borrow().clone();
        match (status, target) {
            (Some(Status::Ready(_)), Some(Target::Key(command))) => app::play(command),
            (Some(Status::Ready(track)), Some(Target::Mute)) => app::mute(track.volume),
            (Some(Status::Ready(_)), Some(Target::Like)) => app::like(),
            (Some(Status::Ready(_)), Some(Target::List)) => {
                let area = self.ivars().layout.borrow().list;
                if let Some(area) = area {
                    app::pick(self, area);
                }
            }
            (Some(Status::Ready(_)) | Some(Status::Closed), Some(Target::Open)) => app::open_spotify(),
            (Some(Status::NotAskedYet), _) => app::connect(),
            (Some(Status::Refused), _) => app::open_automation_settings(),
            _ => {}
        }
    }

    /// Volume ou avancement, tant que le bouton de la souris est enfoncé.
    fn slide(&self, point: CGPoint) {
        let model = self.ivars();
        let layout = model.layout.borrow();
        let part = |bar: &CGRect| ((point.x - bar.origin.x) / bar.size.width).clamp(0.0, 1.0);
        match (model.pressed.get(), &layout.volume, &layout.progress) {
            (Some(Target::Volume), Some(bar), _) => {
                let volume = (part(bar) * 100.0).round() as i32;
                drop(layout);
                app::set_volume(volume);
            }
            (Some(Target::Progress), _, Some(bar)) => {
                model.seeking.set(Some(part(bar)));
                self.setNeedsDisplay(true);
            }
            _ => {}
        }
    }

    fn seek(&self, part: f64) {
        let duration = match &*self.ivars().status.borrow() {
            Some(Status::Ready(track)) => track.duration,
            _ => return,
        };
        app::seek(part * duration);
    }

    /// La molette règle le volume, où que soit le pointeur sur le panneau.
    fn scroll(&self, event: &NSEvent) {
        let model = self.ivars();
        let volume = match &*model.status.borrow() {
            Some(Status::Ready(track)) => track.volume,
            _ => return,
        };
        // Pousser vers le haut augmente, quel que soit le sens de défilement choisi.
        let up = if event.isDirectionInvertedFromDevice() { -1.0 } else { 1.0 } * event.scrollingDeltaY();
        let speed = if event.hasPreciseScrollingDeltas() { 0.35 } else { 1.7 };
        let total = model.scrolled.get() + up * speed;
        let step = total.trunc();
        model.scrolled.set(total - step);
        if step != 0.0 {
            model.flash.set(model.layout.borrow().volume.is_none().then(Instant::now));
            app::set_volume((volume + step as i32).clamp(0, 100));
        }
    }

    fn point_at(&self, target: Option<Target>) {
        if self.ivars().pointed.replace(target) != target {
            self.setNeedsDisplay(true);
        }
    }

    fn place(&self, event: &NSEvent) -> CGPoint {
        self.convertPoint_fromView(event.locationInWindow(), None)
    }

    fn target(&self, point: CGPoint) -> Option<Target> {
        let model = self.ivars();
        if !contains(&self.bounds(), point) {
            return None;
        }
        if !matches!(&*model.status.borrow(), Some(Status::Ready(_))) {
            return Some(Target::Open);
        }
        let layout = model.layout.borrow();
        let near = |area: &Option<CGRect>| area.is_some_and(|a| contains(&grown(&a, GRIP), point));
        if let Some((command, _)) = layout.keys.iter().find(|(_, area)| contains(area, point)) {
            return Some(Target::Key(*command));
        }
        let on = |area: &Option<CGRect>| area.is_some_and(|a| contains(&a, point));
        if on(&layout.like) || on(&layout.list) {
            let usable = model.heart.get() != Heart::Nothing;
            return usable.then_some(if on(&layout.like) { Target::Like } else { Target::List });
        }
        if layout.speaker.is_some_and(|a| contains(&a, point)) {
            return Some(Target::Mute);
        }
        if near(&layout.volume) {
            return Some(Target::Volume);
        }
        // Le titre est juste au-dessus : la barre ne déborde que d'un peu.
        if layout.progress.is_some_and(|a| contains(&grown(&a, 4.0), point)) {
            return Some(Target::Progress);
        }
        [Some(layout.cover), layout.title, layout.detail]
            .iter()
            .flatten()
            .any(|a| contains(a, point))
            .then_some(Target::Open)
    }

    fn draw(&self) {
        let model = self.ivars();
        let layout = model.layout.borrow();
        let status = model.status.borrow();
        let Some(status) = &*status else { return };
        let ink = NSColor::labelColor();
        let pointed = model.pointed.get();

        let cover = model.cover.borrow();
        let icon = model.icon.borrow();
        match (status, &*cover, &*icon) {
            (Status::Ready(_), Some(cover), _) => draw_cover(cover, &layout.cover, layout.scale),
            (_, _, Some(icon)) => draw_image(icon, layout.cover, 1.0),
            _ => draw_symbol("music.note", &layout.cover, 24.0 * layout.scale, &ink),
        }
        if pointed == Some(Target::Open) {
            NSColor::labelColor().colorWithAlphaComponent(0.10).setFill();
            rounded(&layout.cover, 10.0 * layout.scale).fill();
        }

        let (title, detail) = words(status);
        let flash = match (status, model.flash.get()) {
            (Status::Ready(track), Some(_)) => Some(format!("{} {} %", t("Volume", "Volume"), track.volume)),
            _ => model.notice.borrow().as_ref().map(|(text, _)| text.clone()),
        };
        // Le volume réglé à la molette, ou un message, remplace un instant l'artiste, ou le titre s'il est seul.
        let (title, detail) = match &flash {
            Some(flash) if layout.detail.is_some() => (title, flash.as_str()),
            Some(flash) => (flash.as_str(), detail),
            None => (title, detail),
        };
        if let Some(mut area) = layout.title {
            if detail.is_empty()
                && let Some(below) = &layout.detail
            {
                area.origin.y += below.size.height / 2.0;
            }
            draw_text(title, &area, (13.0 * layout.scale).max(10.5), semibold(), &ink);
        }
        if let Some(area) = &layout.detail {
            draw_text(
                detail,
                area,
                (11.0 * layout.scale).max(9.5),
                regular(),
                &NSColor::secondaryLabelColor(),
            );
        }
        let Status::Ready(track) = status else { return };

        if let Some(bar) = &layout.progress {
            let part = model.seeking.get().unwrap_or(match track.duration {
                d if d > 0.0 => track.position_now() / d,
                _ => 0.0,
            });
            draw_bar(bar, part, pointed == Some(Target::Progress) || model.seeking.get().is_some());
        }
        for (command, area) in &layout.keys {
            if pointed == Some(Target::Key(*command)) {
                ink.colorWithAlphaComponent(0.14).setFill();
                rounded(area, area.size.height / 2.0).fill();
            }
            let (name, size) = match command {
                Command::Previous => ("backward.fill", 13.0),
                Command::Toggle if track.playing => ("pause.fill", 20.0),
                Command::Toggle => ("play.fill", 20.0),
                Command::Next => ("forward.fill", 13.0),
            };
            draw_symbol(name, area, size * layout.scale, &ink);
        }
        let heart = model.heart.get();
        let like = match heart {
            Heart::On => "checkmark.circle.fill",
            Heart::Expired => "exclamationmark.circle",
            _ => "plus.circle",
        };
        for (area, name, target) in
            [(&layout.like, like, Target::Like), (&layout.list, "text.badge.plus", Target::List)]
        {
            let Some(area) = area else { continue };
            let color = match heart {
                Heart::Nothing => &NSColor::quaternaryLabelColor(),
                _ if pointed == Some(target) => &ink,
                Heart::On if target == Target::Like => &ink,
                _ => &NSColor::secondaryLabelColor(),
            };
            draw_symbol(name, area, 15.0 * layout.scale, color);
        }
        if let Some(area) = &layout.speaker {
            let name = match track.volume {
                0 => "speaker.slash.fill",
                1..=33 => "speaker.wave.1.fill",
                34..=66 => "speaker.wave.2.fill",
                _ => "speaker.wave.3.fill",
            };
            let color = if pointed == Some(Target::Mute) { &ink } else { &NSColor::secondaryLabelColor() };
            draw_symbol(name, area, 12.0 * layout.scale, color);
        }
        if let Some(bar) = &layout.volume {
            let held = pointed == Some(Target::Volume) || model.pressed.get() == Some(Target::Volume);
            draw_bar(bar, f64::from(track.volume) / 100.0, held);
        }
    }
}

/// Titre et ligne du dessous.
fn words(status: &Status) -> (&str, &str) {
    match status {
        Status::Ready(Track { title, artist, .. }) if !title.is_empty() => (title, artist),
        Status::Ready(_) => (t("Rien en lecture", "Nothing playing"), ""),
        Status::Closed => ("Spotify", t("Cliquez pour l'ouvrir", "Click to open it")),
        Status::NotAskedYet => {
            (t("Relier Spotify", "Connect Spotify"), t("Cliquez, puis acceptez", "Click, then accept"))
        }
        Status::Refused => (
            t("Spotify non autorisé", "Spotify not allowed"),
            t("Cliquez pour les Réglages", "Click for Settings"),
        ),
    }
}

fn rounded(r: &CGRect, radius: f64) -> Retained<NSBezierPath> {
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(*r, radius, radius)
}

/// Barre remplie jusqu'à `part`, avec sa poignée quand on la survole.
fn draw_bar(bar: &CGRect, part: f64, held: bool) {
    let ink = NSColor::labelColor();
    let round = bar.size.height / 2.0;
    ink.colorWithAlphaComponent(0.2).setFill();
    rounded(bar, round).fill();
    let width = bar.size.width * part.clamp(0.0, 1.0);
    ink.colorWithAlphaComponent(if held { 1.0 } else { 0.75 }).setFill();
    if width >= 1.0 {
        rounded(&rect(bar.origin.x, bar.origin.y, width.max(bar.size.height), bar.size.height), round).fill();
    }
    if held {
        let side = 10.0;
        let middle = bar.origin.y + round;
        rounded(&rect(bar.origin.x + width - side / 2.0, middle - side / 2.0, side, side), side / 2.0).fill();
    }
}

/// Remplit le carré, en rognant une pochette qui ne serait pas carrée.
fn draw_cover(image: &NSImage, area: &CGRect, scale: f64) {
    let size = image.size();
    let zoom = (area.size.width / size.width.max(1.0)).max(area.size.height / size.height.max(1.0));
    let (w, h) = (size.width * zoom, size.height * zoom);
    let middle = center(area);
    NSGraphicsContext::saveGraphicsState_class();
    rounded(area, 10.0 * scale).addClip();
    draw_image(image, rect(middle.x - w / 2.0, middle.y - h / 2.0, w, h), 1.0);
    NSGraphicsContext::restoreGraphicsState_class();
}

fn draw_symbol(name: &str, area: &CGRect, size: f64, color: &NSColor) {
    let Some(image) =
        NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)
    else {
        return;
    };
    let tint = if name == "checkmark.circle.fill" {
        // Plein, avec la coche en creux : il se distingue d'un coup d'œil du « + ».
        let colors = NSArray::from_slice(&[&*NSColor::windowBackgroundColor(), color]);
        NSImageSymbolConfiguration::configurationWithPaletteColors(&colors)
    } else {
        NSImageSymbolConfiguration::configurationWithHierarchicalColor(color)
    };
    let look = NSImageSymbolConfiguration::configurationWithPointSize_weight(size, medium())
        .configurationByApplyingConfiguration(&tint);
    let Some(image) = image.imageWithSymbolConfiguration(&look) else { return };
    let (size, middle) = (image.size(), center(area));
    draw_image(
        &image,
        rect(middle.x - size.width / 2.0, middle.y - size.height / 2.0, size.width, size.height),
        1.0,
    );
}

fn draw_image(image: &NSImage, frame: CGRect, opacity: f64) {
    // SAFETY: sans indications particulières de rendu.
    unsafe {
        image.drawInRect_fromRect_operation_fraction_respectFlipped_hints(
            frame,
            CGRect::ZERO,
            NSCompositingOperation::SourceOver,
            opacity,
            true,
            None,
        );
    }
}

fn regular() -> f64 {
    // SAFETY: constante exportée par AppKit.
    unsafe { NSFontWeightRegular }
}

fn medium() -> f64 {
    // SAFETY: constante exportée par AppKit.
    unsafe { NSFontWeightMedium }
}

fn semibold() -> f64 {
    // SAFETY: constante exportée par AppKit.
    unsafe { NSFontWeightSemibold }
}

fn draw_text(text: &str, area: &CGRect, size: f64, weight: f64, color: &NSColor) {
    let style = NSMutableParagraphStyle::new();
    style.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    let font = NSFont::systemFontOfSize_weight(size, weight);
    // SAFETY: chaque attribut reçoit le type d'objet que sa clé attend.
    unsafe {
        let keys: [&NSAttributedStringKey; 3] =
            [NSFontAttributeName, NSForegroundColorAttributeName, NSParagraphStyleAttributeName];
        let values: [&AnyObject; 3] = [&font, color, &style];
        let attributes = NSDictionary::from_slices(&keys, &values);
        NSString::from_str(text).drawInRect_withAttributes(*area, Some(&attributes));
    }
}

/// Vignette carrée aux coins arrondis. Une image de playlist peut être grande : on ne garde pas
/// l'original en mémoire.
pub fn thumbnail(data: &[u8], side: f64) -> Option<Retained<NSImage>> {
    let image = decode(data)?;
    let small = NSImage::initWithSize(NSImage::alloc(), CGSize::new(side, side));
    #[allow(deprecated)]
    small.lockFocus();
    draw_cover(&image, &rect(0.0, 0.0, side, side), 0.4);
    #[allow(deprecated)]
    small.unlockFocus();
    Some(small)
}

/// Image à partir d'un fichier téléchargé.
pub fn decode(data: &[u8]) -> Option<Retained<NSImage>> {
    let image = NSImage::initWithData(NSImage::alloc(), &objc2_foundation::NSData::with_bytes(data))?;
    (image.size() != CGSize::ZERO).then_some(image)
}
