//! Panneau de verre posé à côté du Dock, qui ne prend jamais la main sur l'app active.

use crate::backdrop::{self, Watcher};
use crate::board::Board;
use crate::layout::rect;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::{ClassType, MainThreadMarker, MainThreadOnly, available};
use objc2_app_kit::{
    NSAnimatablePropertyContainer, NSAnimationContext, NSAutoresizingMaskOptions, NSBackingStoreType,
    NSColor, NSGlassEffectView, NSGlassEffectViewStyle, NSPanel, NSView, NSVisualEffectBlendingMode,
    NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWindowCollectionBehavior,
    NSWindowStyleMask,
};
use objc2_core_foundation::CGRect;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

/// Juste sous le Dock (niveau 20) : ses menus et ses bulles passent devant.
const LEVEL: isize = 19;
/// Arrondi du Dock, par rapport à son épaisseur.
const ROUNDNESS: f64 = 0.3;
const MOVE: f64 = 0.2;

enum Glass {
    Liquid(Retained<NSGlassEffectView>),
    Frosted(Retained<NSVisualEffectView>),
}

pub struct Panel {
    panel: Retained<NSPanel>,
    glass: Glass,
    pub board: Retained<Board>,
    /// Place voulue ; pendant un déplacement, le panneau n'y est pas encore.
    target: RefCell<Option<CGRect>>,
    /// Début du dernier déplacement ou fondu.
    changed: Cell<Instant>,
    visible: Rc<Cell<bool>>,
    _watcher: Option<Retained<Watcher>>,
}

impl Panel {
    pub fn new(mtm: MainThreadMarker) -> Self {
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            rect(0.0, 0.0, 10.0, 10.0),
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        let board = Board::new(mtm);
        board.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        // SAFETY: `Panel` garde la fenêtre en vie, elle ne doit pas se libérer seule.
        unsafe { panel.setReleasedWhenClosed(false) };
        panel.setLevel(LEVEL);
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(true);
        panel.setHidesOnDeactivate(false);
        panel.setAcceptsMouseMovedEvents(true);
        // Présent sur tous les bureaux, immobile dans Mission Control, absent du plein écran : comme le Dock.
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle
                | NSWindowCollectionBehavior::FullScreenNone,
        );
        let glass = background(&board, mtm);
        let mut watcher = None;
        match &glass {
            Glass::Liquid(glass) => {
                // La mesure se fait sous le verre, pour ne pas dépendre de sa teinte.
                let base = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, 100.0, 100.0));
                glass.setFrame(base.bounds());
                glass.setAutoresizingMask(
                    NSAutoresizingMaskOptions::ViewWidthSizable
                        | NSAutoresizingMaskOptions::ViewHeightSizable,
                );
                base.addSubview(glass);
                watcher = backdrop::watch(&base, mtm);
                if watcher.is_some() {
                    // Le verre du Dock. Trop transparent pour s'en servir sans connaître le fond.
                    glass.setStyle(NSGlassEffectViewStyle::Clear);
                    // Avec la mesure, l'ombre suivrait la fenêtre, carrée, et non le verre.
                    panel.setHasShadow(false);
                }
                panel.setContentView(Some(&base));
            }
            Glass::Frosted(view) => panel.setContentView(Some(view)),
        }
        Self {
            panel,
            glass,
            board,
            target: RefCell::default(),
            changed: Cell::new(Instant::now()),
            visible: Rc::default(),
            _watcher: watcher,
        }
    }

    pub fn show(&self, frame: CGRect) {
        let moved = self.target.replace(Some(frame)) != Some(frame);
        if self.visible.replace(true) {
            if moved {
                self.changed.set(Instant::now());
                self.round(&frame);
                let panel = self.panel.clone();
                animate(move || panel.animator().setFrame_display(frame, true), || {});
            } else if self.changed.get().elapsed().as_secs_f64() > 2.0 * MOVE {
                self.settle(frame);
            }
            return;
        }
        self.changed.set(Instant::now());
        self.round(&frame);
        self.panel.setFrame_display(frame, true);
        self.panel.invalidateShadow();
        self.panel.setAlphaValue(0.0);
        self.panel.orderFrontRegardless();
        let panel = self.panel.clone();
        animate(move || panel.animator().setAlphaValue(1.0), || {});
    }

    /// Écran éteint ou verrouillé, macOS laisse les animations en plan : on les termine.
    fn settle(&self, frame: CGRect) {
        if self.panel.frame() != frame {
            self.panel.setFrame_display(frame, true);
        }
        if self.panel.alphaValue() < 1.0 {
            self.panel.setAlphaValue(1.0);
        }
    }

    pub fn hide(&self) {
        if !self.visible.replace(false) {
            return;
        }
        self.target.replace(None);
        let (panel, after, visible) = (self.panel.clone(), self.panel.clone(), self.visible.clone());
        animate(
            move || panel.animator().setAlphaValue(0.0),
            move || {
                // Le panneau a pu revenir pendant le fondu.
                if !visible.get() {
                    after.orderOut(None);
                }
            },
        );
    }

    /// Place du panneau, s'il est affiché.
    pub fn frame(&self) -> Option<CGRect> {
        *self.target.borrow()
    }

    fn round(&self, frame: &CGRect) {
        let radius = frame.size.height.min(frame.size.width) * ROUNDNESS;
        match &self.glass {
            Glass::Liquid(view) => view.setCornerRadius(radius),
            Glass::Frosted(view) => {
                if let Some(layer) = view.layer() {
                    layer.setCornerRadius(radius);
                }
            }
        }
    }
}

fn animate(change: impl Fn() + 'static, then: impl Fn() + 'static) {
    let changes = RcBlock::new(move |context: std::ptr::NonNull<NSAnimationContext>| {
        // SAFETY: AppKit passe un contexte valide pour la durée du bloc.
        unsafe { context.as_ref() }.setDuration(MOVE);
        change();
    });
    NSAnimationContext::runAnimationGroup_completionHandler(&changes, Some(&RcBlock::new(then)));
}

/// Verre de macOS 26, ou matériau translucide des versions précédentes.
fn background(board: &Board, mtm: MainThreadMarker) -> Glass {
    if available!(macos = 26.0) {
        let glass = NSGlassEffectView::new(mtm);
        glass.setContentView(Some(board));
        return Glass::Liquid(glass);
    }
    let effect = NSVisualEffectView::new(mtm);
    effect.setMaterial(NSVisualEffectMaterial::Popover);
    effect.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    effect.setState(NSVisualEffectState::Active);
    effect.setWantsLayer(true);
    if let Some(layer) = effect.layer() {
        layer.setMasksToBounds(true);
    }
    board.setFrame(effect.bounds());
    effect.addSubview(board.as_super());
    Glass::Frosted(effect)
}
