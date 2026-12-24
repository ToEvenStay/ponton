//! Titres likés et playlists, par l'API Web de Spotify.
//!
//! L'app Spotify n'en dit rien aux autres apps : il faut un compte relié. Chacun passe par
//! l'identifiant qu'il a créé chez Spotify, et Ponton n'a ni serveur ni secret.
//!
//! Tout ici prend le temps du réseau : jamais sur le thread principal.

use crate::shelf::{self, Node};
use block2::RcBlock;
use objc2_foundation::{
    NSData, NSError, NSHTTPURLResponse, NSMutableURLRequest, NSString, NSURL, NSURLRequestCachePolicy,
    NSURLResponse, NSURLSession,
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError, mpsc};
use std::time::{Duration, Instant};

/// Adresse à déclarer chez Spotify, où le navigateur revient après l'accord.
pub const REDIRECT: &str = "http://127.0.0.1:8921/callback";
const PORT: u16 = 8921;
/// Page où chacun crée son identifiant.
pub const DASHBOARD: &str = "https://developer.spotify.com/dashboard";

const AUTHORIZE: &str = "https://accounts.spotify.com/authorize";
const TOKEN: &str = "https://accounts.spotify.com/api/token";
const API: &str = "https://api.spotify.com/v1";
const SCOPES: &str = "user-library-read user-library-modify playlist-read-private \
                      playlist-read-collaborative playlist-modify-public playlist-modify-private";

/// Temps laissé pour accepter dans le navigateur.
const PATIENCE: Duration = Duration::from_secs(300);
const TIMEOUT: f64 = 15.0;
/// Le jeton est renouvelé un peu avant sa fin.
const EARLY: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fault {
    /// Accord expiré ou retiré : il faut relier de nouveau.
    Expired,
    /// Refusé dans le navigateur, ou jamais accepté.
    Declined,
    /// Une autre demande a pris la place de celle-ci.
    Replaced,
    /// Spotify demande de patienter.
    Busy,
    /// Réseau absent, ou réponse inattendue.
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    /// Adresse de son image. Vide : elle n'en a pas.
    pub image: String,
    /// Le morceau demandé y est-il ? `None` : pas encore vérifié.
    pub has: Option<bool>,
}

#[derive(Default)]
struct Session {
    client: String,
    refresh: String,
    access: Option<(String, Instant)>,
    me: String,
    /// Version actuelle de chaque playlist : elle change à chaque modification.
    snapshots: HashMap<String, String>,
    /// Contenu des playlists déjà lues, avec la version lue.
    contents: HashMap<String, (String, HashSet<String>)>,
    /// Spotify a demandé d'attendre jusque-là.
    wait: Option<Instant>,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);
/// Seule la dernière demande d'accord compte.
static ATTEMPT: AtomicU64 = AtomicU64::new(0);

fn session() -> MutexGuard<'static, Option<Session>> {
    SESSION.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Un morceau du catalogue : ni publicité, ni podcast, ni fichier local.
pub fn is_track(uri: &str) -> bool {
    uri.strip_prefix("spotify:track:").is_some_and(plain)
}

/// L'identifiant copié chez Spotify a-t-il la bonne forme ?
pub fn is_client(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn plain(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

// --- Compte relié ---

/// Lisible par ce seul compte du Mac. Le trousseau redemanderait un mot de passe à chaque
/// version, faute de certificat payant.
fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support/Ponton/spotify.json"))
}

/// Retrouve le compte relié lors d'une ouverture précédente.
pub fn restore() -> bool {
    let read = || {
        let saved: Value = serde_json::from_slice(&std::fs::read(file()?).ok()?).ok()?;
        let (client, refresh) = (text(&saved, "client"), text(&saved, "refresh"));
        (!client.is_empty() && !refresh.is_empty()).then(|| Session { client, refresh, ..Session::default() })
    };
    let found = read();
    let linked = found.is_some();
    *session() = found;
    linked
}

/// Oublie le compte sur ce Mac.
pub fn forget() {
    ATTEMPT.fetch_add(1, Ordering::AcqRel);
    *session() = None;
    if let Some(file) = file() {
        let _ = std::fs::remove_file(file);
    }
}

fn save(client: &str, refresh: &str) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let file = file().ok_or(ErrorKind::NotFound)?;
    if let Some(folder) = file.parent() {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
    }
    // Remplacé d'un coup : une coupure ne laisse pas un fichier à moitié écrit.
    let draft = file.with_extension("new");
    let _ = std::fs::remove_file(&draft);
    let mut out = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&draft)?;
    out.write_all(json!({ "client": client, "refresh": refresh }).to_string().as_bytes())?;
    std::fs::rename(draft, file)
}

/// Demande l'accord dans le navigateur, et attend la réponse.
pub fn link(client: &str, page: &str, browse: impl FnOnce(String)) -> Result<(), Fault> {
    let attempt = ATTEMPT.fetch_add(1, Ordering::AcqRel) + 1;
    // Port pris : Spotify accepte n'importe quel autre port de ce Mac.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, PORT))
        .or_else(|_| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))
        .map_err(|_| Fault::Failed)?;
    listener.set_nonblocking(true).map_err(|_| Fault::Failed)?;
    let port = listener.local_addr().map_err(|_| Fault::Failed)?.port();
    let redirect = REDIRECT.replace(&PORT.to_string(), &port.to_string());
    let (verifier, state) = (random(), random());
    browse(format!(
        "{}?{}",
        server(AUTHORIZE),
        form(&[
            ("client_id", client),
            ("response_type", "code"),
            ("redirect_uri", &redirect),
            ("state", &state),
            ("scope", SCOPES),
            ("code_challenge_method", "S256"),
            ("code_challenge", &base64url(&sha256(verifier.as_bytes()))),
        ])
    ));

    let limit = Instant::now() + PATIENCE;
    let code = loop {
        if ATTEMPT.load(Ordering::Acquire) != attempt {
            return Err(Fault::Replaced);
        }
        if Instant::now() >= limit {
            return Err(Fault::Declined);
        }
        match listener.accept() {
            Ok((stream, _)) => {
                if let Some(answer) = greet(stream, &state, page) {
                    break answer.ok_or(Fault::Declined)?;
                }
            }
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
        }
    };
    let body = form(&[
        ("grant_type", "authorization_code"),
        ("code", &code),
        ("redirect_uri", &redirect),
        ("client_id", client),
        ("code_verifier", &verifier),
    ]);
    let mut new = Session { client: client.to_owned(), ..Session::default() };
    new.renew(&body)?;
    if ATTEMPT.load(Ordering::Acquire) != attempt {
        return Err(Fault::Replaced);
    }
    *session() = Some(new);
    Ok(())
}

/// Répond au navigateur. `None` : ce n'était pas le retour attendu. `Some(None)` : refusé.
fn greet(mut stream: TcpStream, state: &str, page: &str) -> Option<Option<String>> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    stream.set_write_timeout(Some(Duration::from_secs(2))).ok()?;
    let mut head = Vec::new();
    let mut part = [0; 2048];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") && head.len() < 16_384 {
        match stream.read(&mut part) {
            Ok(read) if read > 0 => head.extend_from_slice(&part[..read]),
            _ => break,
        }
    }
    let answer = returned(&String::from_utf8_lossy(&head), state);
    let (status, body) = if answer.is_some() { ("200 OK", page) } else { ("404 Not Found", "") };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    answer
}

/// Lit le code dans la première ligne de la requête, si elle répond bien à notre demande.
fn returned(head: &str, state: &str) -> Option<Option<String>> {
    let query = head.lines().next()?.strip_prefix("GET /callback?")?.split(' ').next()?;
    let value =
        |name: &str| query.split('&').find_map(|pair| pair.strip_prefix(name)?.strip_prefix('=')).map(decode);
    (value("state")? == state).then(|| value("code"))
}

// --- Likes ---

pub fn liked(uri: &str) -> Result<bool, Fault> {
    let answer = call("GET", &format!("/me/library/contains?{}", form(&[("uris", uri)])), None)?;
    answer.get(0).and_then(Value::as_bool).ok_or(Fault::Failed)
}

pub fn like(uri: &str, on: bool) -> Result<(), Fault> {
    let method = if on { "PUT" } else { "DELETE" };
    call(method, &format!("/me/library?{}", form(&[("uris", uri)])), None).map(|_| ())
}

// --- Playlists ---

/// Playlists que ce compte peut modifier, et leur rangement : l'ordre et les dossiers de l'app.
pub fn playlists(uri: &str) -> Result<(Vec<Playlist>, Vec<Node>), Fault> {
    let mut me = session().as_ref().ok_or(Fault::Expired)?.me.clone();
    if me.is_empty() {
        me = text(&call("GET", "/me", None)?, "id");
        if let Some(session) = &mut *session() {
            session.me.clone_from(&me);
        }
    }
    let mut found = Vec::new();
    let mut offset = 0;
    loop {
        let page = call("GET", &format!("/me/playlists?limit=50&offset={offset}"), None)?;
        let items = page["items"].as_array().ok_or(Fault::Failed)?;
        found.extend(items.iter().filter_map(|item| editable(item, &me)));
        offset += items.len();
        if items.is_empty() || page["next"].is_null() {
            break;
        }
    }
    let mut lists = Vec::new();
    if let Some(session) = &mut *session() {
        for (mut playlist, snapshot) in found {
            playlist.has = session
                .contents
                .get(&playlist.id)
                .and_then(|(read, tracks)| (*read == snapshot).then(|| tracks.contains(uri)));
            session.snapshots.insert(playlist.id.clone(), snapshot);
            lists.push(playlist);
        }
    }
    let shelf = arrange(shelf::read(&me).unwrap_or_default(), &lists);
    Ok((lists, shelf))
}

/// Ne garde du rangement que les playlists proposées, et met à la fin celles qu'il ignore.
fn arrange(shelf: Vec<Node>, lists: &[Playlist]) -> Vec<Node> {
    fn keep(nodes: Vec<Node>, left: &mut Vec<&str>) -> Vec<Node> {
        let keep = |node| match node {
            Node::List(id) => {
                let place = left.iter().position(|l| *l == id)?;
                left.remove(place);
                Some(Node::List(id))
            }
            Node::Folder(name, inside) => {
                let inside = keep(inside, left);
                (!inside.is_empty()).then_some(Node::Folder(name, inside))
            }
        };
        nodes.into_iter().filter_map(keep).collect()
    }
    let mut left = lists.iter().map(|l| l.id.as_str()).collect();
    let mut all = keep(shelf, &mut left);
    all.extend(left.into_iter().map(|id| Node::List(id.to_owned())));
    all
}

/// La plus petite image encore nette, ou la seule.
fn picture(item: &Value) -> String {
    let images = item["images"].as_array().map(Vec::as_slice).unwrap_or_default();
    let sharp = images.iter().filter(|i| i["width"].as_u64().is_some_and(|w| w >= 60));
    let best = sharp.min_by_key(|i| i["width"].as_u64()).or(images.first());
    best.map(|i| text(i, "url")).unwrap_or_default()
}

/// La playlist et sa version, si ce compte peut y ajouter des morceaux.
fn editable(item: &Value, me: &str) -> Option<(Playlist, String)> {
    let id = text(item, "id");
    let allowed = item["owner"]["id"] == me || item["collaborative"] == true;
    (allowed && plain(&id)).then(|| {
        (
            Playlist { id, name: text(item, "name"), image: picture(item), has: None },
            text(item, "snapshot_id"),
        )
    })
}

/// Ajoute le morceau, sauf s'il y est déjà : répond alors `false`.
pub fn add(playlist: &str, uri: &str) -> Result<bool, Fault> {
    if contents(playlist)?.contains(uri) {
        return Ok(false);
    }
    let path = format!("/playlists/{playlist}/items");
    let answer = call("POST", &path, Some(json!({ "uris": [uri] })));
    changed(playlist, answer, |tracks| {
        tracks.insert(uri.to_owned());
    })?;
    Ok(true)
}

pub fn remove(playlist: &str, uri: &str) -> Result<(), Fault> {
    let path = format!("/playlists/{playlist}/items");
    let answer = call("DELETE", &path, Some(json!({ "items": [{ "uri": uri }] })));
    changed(playlist, answer, |tracks| {
        tracks.remove(uri);
    })
}

/// Tient à jour le contenu connu. Dans le doute, l'oublie : il sera relu.
fn changed(
    playlist: &str,
    answer: Result<Value, Fault>,
    change: impl FnOnce(&mut HashSet<String>),
) -> Result<(), Fault> {
    if let Some(session) = &mut *session()
        && let Some((_, mut tracks)) = session.contents.remove(playlist)
        && let Ok(answer) = &answer
    {
        change(&mut tracks);
        let snapshot = text(answer, "snapshot_id");
        session.snapshots.insert(playlist.to_owned(), snapshot.clone());
        session.contents.insert(playlist.to_owned(), (snapshot, tracks));
    }
    answer.map(|_| ())
}

/// Tous les morceaux de la playlist, relus seulement si elle a changé.
fn contents(playlist: &str) -> Result<HashSet<String>, Fault> {
    let snapshot = session().as_ref().and_then(|s| s.snapshots.get(playlist).cloned()).unwrap_or_default();
    if let Some(session) = &*session()
        && let Some((read, tracks)) = session.contents.get(playlist)
        && *read == snapshot
    {
        return Ok(tracks.clone());
    }
    let mut tracks = HashSet::new();
    let mut offset = 0;
    loop {
        let query =
            form(&[("fields", "total,items(item(uri))"), ("limit", "100"), ("offset", &offset.to_string())]);
        let page = call("GET", &format!("/playlists/{playlist}/items?{query}"), None)?;
        let items = page["items"].as_array().ok_or(Fault::Failed)?;
        tracks.extend(items.iter().map(|i| text(&i["item"], "uri")).filter(|uri| !uri.is_empty()));
        offset += items.len();
        if items.is_empty() || offset as u64 >= page["total"].as_u64().ok_or(Fault::Failed)? {
            break;
        }
    }
    if let Some(session) = &mut *session() {
        session.contents.insert(playlist.to_owned(), (snapshot, tracks.clone()));
    }
    Ok(tracks)
}

// --- Échanges avec Spotify ---

impl Session {
    /// Obtient un jeton, et garde celui qui permettra le suivant.
    fn renew(&mut self, body: &str) -> Result<(), Fault> {
        let kind = [("Content-Type", "application/x-www-form-urlencoded".to_owned())];
        let (status, _, data) = send("POST", &server(TOKEN), &kind, Some(body.as_bytes()))?;
        let answer: Value = serde_json::from_slice(&data).unwrap_or_default();
        if status != 200 {
            let lost = matches!(answer["error"].as_str(), Some("invalid_grant" | "invalid_client"));
            return Err(if lost { Fault::Expired } else { Fault::Failed });
        }
        let access = text(&answer, "access_token");
        if access.is_empty() {
            return Err(Fault::Failed);
        }
        let life = Duration::from_secs(answer["expires_in"].as_u64().unwrap_or(3600));
        self.access = Some((access, Instant::now() + life.saturating_sub(EARLY)));
        // Absent : l'ancien reste valable.
        let refresh = text(&answer, "refresh_token");
        if !refresh.is_empty() && refresh != self.refresh {
            self.refresh = refresh;
            save(&self.client, &self.refresh).map_err(|_| Fault::Failed)?;
        }
        Ok(())
    }
}

/// Jeton valable, renouvelé au besoin.
fn access(renew: bool) -> Result<String, Fault> {
    let mut session = session();
    let session = session.as_mut().ok_or(Fault::Expired)?;
    if session.wait.is_some_and(|until| Instant::now() < until) {
        return Err(Fault::Busy);
    }
    if renew || session.access.as_ref().is_none_or(|(_, end)| Instant::now() >= *end) {
        let (refresh, client) = (session.refresh.clone(), session.client.clone());
        session.renew(&form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", &refresh),
            ("client_id", &client),
        ]))?;
    }
    session.access.as_ref().map(|(token, _)| token.clone()).ok_or(Fault::Failed)
}

fn call(method: &str, path: &str, body: Option<Value>) -> Result<Value, Fault> {
    let body = body.map(|b| b.to_string());
    let mut renew = false;
    loop {
        let mut headers = vec![("Authorization", format!("Bearer {}", access(renew)?))];
        if body.is_some() {
            headers.push(("Content-Type", "application/json".to_owned()));
        }
        let (status, wait, data) =
            send(method, &server(&format!("{API}{path}")), &headers, body.as_ref().map(|b| b.as_bytes()))?;
        match status {
            // Une réponse vide est normale pour un like.
            200..=299 => return Ok(serde_json::from_slice(&data).unwrap_or_default()),
            401 if !renew => renew = true,
            401 => return Err(Fault::Expired),
            429 => {
                if let Some(session) = &mut *session() {
                    let wait = Duration::from_secs(wait.unwrap_or(5).min(86_400));
                    session.wait = Some(Instant::now() + wait);
                }
                return Err(Fault::Busy);
            }
            _ => return Err(Fault::Failed),
        }
    }
}

/// En développement, `PONTON_SPOTIFY=http://127.0.0.1:…` remplace Spotify par un serveur d'essai.
fn server(url: &str) -> String {
    #[cfg(debug_assertions)]
    if let Ok(other) = std::env::var("PONTON_SPOTIFY") {
        return url
            .replace("https://accounts.spotify.com", &other)
            .replace("https://api.spotify.com", &other);
    }
    url.to_owned()
}

type Reply = (u16, Option<u64>, Vec<u8>);

/// Une requête : état, attente demandée, contenu.
fn send(method: &str, url: &str, headers: &[(&str, String)], body: Option<&[u8]>) -> Result<Reply, Fault> {
    let url = NSURL::URLWithString(&NSString::from_str(url)).ok_or(Fault::Failed)?;
    let request = NSMutableURLRequest::requestWithURL(&url);
    request.setHTTPMethod(&NSString::from_str(method));
    request.setTimeoutInterval(TIMEOUT);
    request.setCachePolicy(NSURLRequestCachePolicy::ReloadIgnoringLocalCacheData);
    request.setHTTPShouldHandleCookies(false);
    for (name, value) in headers {
        request.setValue_forHTTPHeaderField(Some(&NSString::from_str(value)), &NSString::from_str(name));
    }
    if let Some(body) = body {
        request.setHTTPBody(Some(&NSData::with_bytes(body)));
    }
    let (sender, receiver) = mpsc::channel();
    let done = RcBlock::new(move |data: *mut NSData, response: *mut NSURLResponse, _: *mut NSError| {
        // SAFETY: objets valides pour la durée du bloc, ou nuls.
        let (data, response) = unsafe { (data.as_ref(), response.as_ref()) };
        let reply = response.and_then(|r| r.downcast_ref::<NSHTTPURLResponse>()).map(|r| {
            let wait = r.valueForHTTPHeaderField(&NSString::from_str("Retry-After"));
            (
                r.statusCode() as u16,
                wait.and_then(|w| w.to_string().parse().ok()),
                data.map(NSData::to_vec).unwrap_or_default(),
            )
        });
        let _ = sender.send(reply);
    });
    // SAFETY: le bloc a la signature attendue et ne capture que de quoi passer d'un thread à l'autre.
    unsafe { NSURLSession::sharedSession().dataTaskWithRequest_completionHandler(&request, &done) }.resume();
    receiver.recv_timeout(Duration::from_secs(60)).ok().flatten().ok_or(Fault::Failed)
}

// --- Petits outils ---

fn text(value: &Value, name: &str) -> String {
    value[name].as_str().unwrap_or_default().to_owned()
}

fn form(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(name, value)| format!("{name}={}", encode(value))).collect::<Vec<_>>().join("&")
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => char::from(b).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%')
            .then(|| bytes.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(hex.unwrap_or(bytes[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 43 caractères imprévisibles.
fn random() -> String {
    let mut bytes = [0u8; 32];
    // SAFETY: remplit exactement ce tampon.
    unsafe { libc::arc4random_buf(bytes.as_mut_ptr().cast(), bytes.len()) };
    base64url(&bytes)
}

fn sha256(data: &[u8]) -> [u8; 32] {
    unsafe extern "C" {
        /// <CommonCrypto/CommonDigest.h>, dans libSystem.
        fn CC_SHA256(data: *const libc::c_void, len: u32, out: *mut u8) -> *mut u8;
    }
    let mut out = [0; 32];
    // SAFETY: lit `data` sur sa longueur et écrit 32 octets.
    unsafe { CC_SHA256(data.as_ptr().cast(), data.len() as u32, out.as_mut_ptr()) };
    out
}

fn base64url(data: &[u8]) -> String {
    const SIGNS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for part in data.chunks(3) {
        let bits = part.iter().fold(0u32, |all, b| all << 8 | u32::from(*b)) << (8 * (3 - part.len()));
        for i in 0..=part.len() {
            out.push(char::from(SIGNS[(bits >> (18 - 6 * i) & 63) as usize]));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calcule_la_preuve_de_la_norme() {
        // Exemple de la RFC 7636, annexe B.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(base64url(&sha256(verifier.as_bytes())), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert_eq!(random().len(), 43);
        assert_ne!(random(), random());
    }

    #[test]
    fn ne_croit_que_le_retour_attendu() {
        let read = |line: &str| returned(&format!("{line} HTTP/1.1\r\nHost: x\r\n\r\n"), "abc");
        assert_eq!(read("GET /callback?code=a%2Db&state=abc"), Some(Some("a-b".into())));
        assert_eq!(read("GET /callback?error=access_denied&state=abc"), Some(None));
        assert_eq!(read("GET /callback?code=a&state=autre"), None);
        assert_eq!(read("GET /callback?code=a"), None);
        assert_eq!(read("GET /favicon.ico"), None);
        assert_eq!(returned("", "abc"), None);
    }

    #[test]
    fn encode_et_relit_les_adresses() {
        assert_eq!(
            form(&[("uris", "spotify:track:4a"), ("b", "é &")]),
            "uris=spotify%3Atrack%3A4a&b=%C3%A9%20%26"
        );
        assert_eq!(decode("%C3%A9%20%26%"), "é &%");
    }

    #[test]
    fn ne_propose_que_les_playlists_modifiables() {
        let list = |owner: &str, shared: bool| json!({ "id": "4a", "name": "N", "snapshot_id": "s", "owner": { "id": owner }, "collaborative": shared });
        assert!(editable(&list("moi", false), "moi").is_some());
        assert!(editable(&list("autre", true), "moi").is_some());
        assert!(editable(&list("autre", false), "moi").is_none());
        assert!(editable(&Value::Null, "moi").is_none());
    }

    #[test]
    fn range_comme_dans_spotify() {
        let node = |id: &str| Node::List(id.into());
        let lists = ["a", "b", "c"].map(|id| Playlist {
            id: id.into(),
            name: String::new(),
            image: String::new(),
            has: None,
        });
        let shelf = vec![
            Node::Folder("Vide".into(), vec![node("editoriale")]),
            Node::Folder("D".into(), vec![node("c"), node("editoriale")]),
            node("a"),
        ];
        let expected = [Node::Folder("D".into(), vec![node("c")]), node("a"), node("b")];
        assert_eq!(arrange(shelf, &lists), expected);
        assert_eq!(arrange(vec![], &lists), ["a", "b", "c"].map(node));
    }

    #[test]
    fn choisit_l_image_la_plus_legere() {
        let image = |url: &str, width: Value| json!({ "url": url, "width": width });
        let item =
            json!({ "images": [image("640", json!(640)), image("300", json!(300)), image("60", json!(60))] });
        assert_eq!(picture(&item), "60");
        assert_eq!(picture(&json!({ "images": [image("seule", Value::Null)] })), "seule");
        assert_eq!(picture(&json!({ "images": null })), "");
    }

    #[test]
    fn distingue_un_morceau_du_reste() {
        assert!(is_track("spotify:track:5J57nYx6PSmIQGytVKUChI"));
        assert!(!is_track("spotify:episode:5J57nYx6PSmIQGytVKUChI"));
        assert!(!is_track("spotify:local:a:b:c:12") && !is_track("spotify:ad:12") && !is_track(""));
        assert!(is_client("0123456789abcdef0123456789abcdef") && !is_client("abc"));
    }
}
