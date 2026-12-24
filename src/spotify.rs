//! Spotify : morceau en cours, commandes et volume, par événements Apple.
//!
//! macOS demande une fois à l'utilisateur d'accepter. On ne provoque cette question
//! que sur un clic.

use objc2::rc::Retained;
use objc2_app_kit::{NSRunningApplication, NSWorkspace, NSWorkspaceOpenConfiguration};
use objc2_foundation::{NSAppleEventDescriptor, NSAppleEventSendOptions, NSData, NSString, NSURL, ns_string};
use std::time::Instant;

/// Spotify annonce ici chaque changement de morceau, lecture ou pause.
pub const CHANGED: &str = "com.spotify.client.PlaybackStateChanged";

/// Codes de <AERegistry.h>, <AEDataModel.h> et du dictionnaire de Spotify.
const CORE: u32 = code(b"core");
const GET: u32 = code(b"getd");
const SET: u32 = code(b"setd");
const SPOTIFY: u32 = code(b"spfy");
const DIRECT: u32 = code(b"----");
const DATA: u32 = code(b"data");
const ERROR: u32 = code(b"errn");
const PROPERTY: u32 = code(b"prop");
const PLAYER_STATE: u32 = code(b"pPlS");
const PLAYING: u32 = code(b"kPSP");
const VOLUME: u32 = code(b"pVol");
const POSITION: u32 = code(b"pPos");
const CURRENT_TRACK: u32 = code(b"pTrk");
const ID: u32 = code(b"ID  ");
const NAME: u32 = code(b"pnam");
const ARTIST: u32 = code(b"pArt");
const DURATION: u32 = code(b"pDur");
const ARTWORK: u32 = code(b"aUrl");

const ANY_RETURN_ID: i16 = -1;
const NO_PROMPT: usize = 0x0002_0000;
const REFUSED: isize = -1743;
const NOT_ASKED_YET: isize = -1744;

const READ_TIMEOUT: f64 = 1.0;
/// Une commande peut attendre que l'utilisateur réponde à macOS.
const COMMAND_TIMEOUT: f64 = 60.0;

/// Seuls serveurs d'où Ponton accepte une pochette.
const COVER_HOSTS: [&str; 2] = [".scdn.co", ".spotifycdn.com"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    Previous,
    Toggle,
    Next,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    /// Identifiant chez Spotify : `spotify:track:…` pour un morceau du catalogue.
    pub uri: String,
    /// Vide : rien n'est chargé dans Spotify.
    pub title: String,
    pub artist: String,
    pub cover: String,
    pub playing: bool,
    /// En secondes.
    pub duration: f64,
    pub position: f64,
    /// Moment où `position` a été lue.
    pub read_at: Instant,
    /// De 0 à 100.
    pub volume: i32,
}

impl Track {
    /// Position actuelle, sans redemander à Spotify.
    pub fn position_now(&self) -> f64 {
        let since = if self.playing { self.read_at.elapsed().as_secs_f64() } else { 0.0 };
        (self.position + since).clamp(0.0, self.duration.max(0.0))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Closed,
    NotAskedYet,
    Refused,
    Ready(Track),
}

const fn code(name: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*name)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spotify {
    pid: i32,
}

impl Spotify {
    pub fn running() -> Option<Self> {
        let apps =
            NSRunningApplication::runningApplicationsWithBundleIdentifier(ns_string!("com.spotify.client"));
        apps.iter().find(|a| !a.isTerminated()).map(|a| Self { pid: a.processIdentifier() })
    }

    /// `None` si Spotify ne répond pas.
    pub fn status(&self) -> Option<Status> {
        let state = match self.read(&property(PLAYER_STATE, None)) {
            Ok(state) => state,
            Err(NOT_ASKED_YET) => return Some(Status::NotAskedYet),
            Err(REFUSED) => return Some(Status::Refused),
            Err(_) => return None,
        };
        let track = property(CURRENT_TRACK, None);
        let of_track = |name| self.read(&property(name, Some(&track))).ok();
        let text =
            |name| of_track(name).and_then(|v| v.stringValue()).map(|s| s.to_string()).unwrap_or_default();
        let position = self.read(&property(POSITION, None)).map_or(0.0, |v| v.doubleValue());
        let read_at = Instant::now();
        Some(Status::Ready(Track {
            uri: text(ID),
            title: text(NAME),
            artist: text(ARTIST),
            cover: text(ARTWORK),
            playing: state.enumCodeValue() == PLAYING,
            // Spotify annonce des secondes, mais répond en millisecondes.
            duration: of_track(DURATION).map_or(0.0, |v| v.doubleValue() / 1000.0),
            position,
            read_at,
            volume: self.read(&property(VOLUME, None)).map_or(0, |v| v.int32Value()),
        }))
    }

    /// Peut afficher la question de macOS, et attend alors la réponse : jamais sur le thread principal.
    pub fn send(&self, command: Command) {
        let id = match command {
            Command::Previous => code(b"Prev"),
            Command::Toggle => code(b"PlPs"),
            Command::Next => code(b"Next"),
        };
        let _ = self
            .event(SPOTIFY, id)
            .sendEventWithOptions_timeout_error(NSAppleEventSendOptions::WaitForReply, COMMAND_TIMEOUT);
    }

    pub fn set_volume(&self, volume: i32) {
        self.set(VOLUME, &NSAppleEventDescriptor::descriptorWithInt32(volume));
    }

    pub fn seek(&self, seconds: f64) {
        self.set(POSITION, &NSAppleEventDescriptor::descriptorWithDouble(seconds));
    }

    /// Fait poser la question de macOS sans toucher à la lecture. Attend la réponse, comme `send`.
    pub fn ask(&self) {
        let _ =
            self.get(&property(PLAYER_STATE, None), NSAppleEventSendOptions::WaitForReply, COMMAND_TIMEOUT);
    }

    fn read(&self, what: &NSAppleEventDescriptor) -> Result<Retained<NSAppleEventDescriptor>, isize> {
        let options = NSAppleEventSendOptions(NSAppleEventSendOptions::WaitForReply.0 | NO_PROMPT);
        self.get(what, options, READ_TIMEOUT)
    }

    fn get(
        &self,
        what: &NSAppleEventDescriptor,
        options: NSAppleEventSendOptions,
        timeout: f64,
    ) -> Result<Retained<NSAppleEventDescriptor>, isize> {
        let event = self.event(CORE, GET);
        event.setParamDescriptor_forKeyword(what, DIRECT);
        let reply = event.sendEventWithOptions_timeout_error(options, timeout).map_err(|e| e.code())?;
        answer(&reply)
    }

    fn set(&self, name: u32, value: &NSAppleEventDescriptor) {
        let event = self.event(CORE, SET);
        event.setParamDescriptor_forKeyword(&property(name, None), DIRECT);
        event.setParamDescriptor_forKeyword(value, DATA);
        let _ = event.sendEventWithOptions_timeout_error(NSAppleEventSendOptions::WaitForReply, READ_TIMEOUT);
    }

    /// Adressé au processus, et non à l'app : une commande ne relance jamais Spotify une fois fermé.
    fn event(&self, class: u32, id: u32) -> Retained<NSAppleEventDescriptor> {
        let target = NSAppleEventDescriptor::descriptorWithProcessIdentifier(self.pid);
        NSAppleEventDescriptor::appleEventWithEventClass_eventID_targetDescriptor_returnID_transactionID(
            class,
            id,
            Some(&target),
            ANY_RETURN_ID,
            0,
        )
    }
}

/// Où Spotify est installé.
pub fn location() -> Option<Retained<NSURL>> {
    NSWorkspace::sharedWorkspace().URLForApplicationWithBundleIdentifier(ns_string!("com.spotify.client"))
}

/// Ouvre Spotify, ou ramène sa fenêtre au premier plan.
pub fn open() {
    if let Some(url) = location() {
        let how = NSWorkspaceOpenConfiguration::configuration();
        NSWorkspace::sharedWorkspace().openApplicationAtURL_configuration_completionHandler(&url, &how, None);
    }
}

/// Télécharge une pochette. Prend le temps du réseau : jamais sur le thread principal.
pub fn cover(address: &str) -> Option<Vec<u8>> {
    let url = NSURL::URLWithString(&NSString::from_str(address))?;
    if !trusted(&url.scheme()?.to_string(), &url.host()?.to_string()) {
        return None;
    }
    NSData::dataWithContentsOfURL(&url).map(|d| d.to_vec())
}

fn trusted(scheme: &str, host: &str) -> bool {
    scheme == "https" && COVER_HOSTS.iter().any(|h| host.ends_with(h))
}

/// Un refus, de macOS ou de Spotify, arrive dans la réponse elle-même et non comme un échec d'envoi.
fn answer(reply: &NSAppleEventDescriptor) -> Result<Retained<NSAppleEventDescriptor>, isize> {
    match reply.paramDescriptorForKeyword(ERROR).map_or(0, |e| e.int32Value()) {
        0 => reply.paramDescriptorForKeyword(DIRECT).ok_or(0),
        error => Err(error as isize),
    }
}

/// « Telle propriété de tel objet », ou de l'app elle-même.
fn property(name: u32, of: Option<&NSAppleEventDescriptor>) -> Retained<NSAppleEventDescriptor> {
    let app = NSAppleEventDescriptor::nullDescriptor();
    let record = NSAppleEventDescriptor::recordDescriptor();
    record.setDescriptor_forKeyword(&NSAppleEventDescriptor::descriptorWithTypeCode(PROPERTY), code(b"want"));
    record.setDescriptor_forKeyword(&NSAppleEventDescriptor::descriptorWithEnumCode(PROPERTY), code(b"form"));
    record.setDescriptor_forKeyword(&NSAppleEventDescriptor::descriptorWithTypeCode(name), code(b"seld"));
    record.setDescriptor_forKeyword(of.unwrap_or(&app), code(b"from"));
    record.coerceToDescriptorType(code(b"obj ")).unwrap_or(record)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn track() -> Track {
        Track {
            uri: String::new(),
            title: "Titre".into(),
            artist: String::new(),
            cover: String::new(),
            playing: true,
            duration: 100.0,
            position: 40.0,
            read_at: Instant::now() - Duration::from_secs(10),
            volume: 50,
        }
    }

    #[test]
    fn la_position_avance_seulement_en_lecture() {
        assert!((track().position_now() - 50.0).abs() < 0.5);
        assert_eq!(Track { playing: false, ..track() }.position_now(), 40.0);
        assert_eq!(Track { duration: 45.0, ..track() }.position_now(), 45.0);
    }

    #[test]
    fn n_accepte_de_pochette_que_de_spotify() {
        assert!(trusted("https", "i.scdn.co"));
        assert!(trusted("https", "image-cdn-ak.spotifycdn.com"));
        assert!(!trusted("http", "i.scdn.co"));
        assert!(!trusted("https", "scdn.co.example.com"));
        assert!(!trusted("file", ""));
    }

    #[test]
    fn designe_le_titre_du_morceau_en_cours() {
        let title = property(NAME, Some(&property(CURRENT_TRACK, None)));
        assert_eq!(title.descriptorType(), code(b"obj "));
        let track = title.descriptorForKeyword(code(b"from")).expect("contient le morceau");
        let wanted = track.descriptorForKeyword(code(b"seld")).expect("contient la propriété");
        assert_eq!(wanted.typeCodeValue(), CURRENT_TRACK);
    }

    #[test]
    fn lit_le_refus_dans_la_reponse() {
        let reply = Spotify { pid: std::process::id() as i32 }.event(code(b"aevt"), code(b"ansr"));
        let number = |n| NSAppleEventDescriptor::descriptorWithInt32(n);
        reply.setParamDescriptor_forKeyword(&number(NOT_ASKED_YET as i32), ERROR);
        assert_eq!(answer(&reply).err(), Some(NOT_ASKED_YET));
        reply.setParamDescriptor_forKeyword(&number(0), ERROR);
        reply.setParamDescriptor_forKeyword(&number(7), DIRECT);
        assert_eq!(answer(&reply).map(|v| v.int32Value()), Ok(7));
    }
}
