//! Ordre et dossiers des playlists, tels que l'app Spotify les garde sur ce Mac.
//!
//! L'API Web les ignore. L'app, elle, les note dans sa base LevelDB : on y lit une seule clé,
//! sans rien écrire. Ce format n'est promis par personne : au moindre doute, `None`, et la
//! liste reste dans l'ordre de l'API, sans dossiers.

use std::cmp::Ordering;
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    /// Identifiant d'une playlist.
    List(String),
    Folder(String, Vec<Node>),
}

/// Début des clés qui gardent le contenu d'une liste. Suivent la longueur de son adresse, un
/// octet, puis l'adresse.
const KIND: &[u8] = b"!pl#slc#";

/// Un index ou un bloc plus gros que cela n'est pas ce qu'on croit.
const LARGEST: u64 = 32 << 20;
const FOOTER: u64 = 48;
const MAGIC: [u8; 8] = [0x57, 0xfb, 0x80, 0x8b, 0x24, 0x75, 0x47, 0xdb];
/// Dossiers dans des dossiers : bien plus que ce que Spotify affiche.
const DEEPEST: usize = 32;

/// Bibliothèque de ce compte, si l'app Spotify la garde sur ce Mac.
pub fn read(user: &str) -> Option<Vec<Node>> {
    let home = std::env::var_os("HOME")?;
    let users = Path::new(&home).join("Library/Application Support/Spotify/PersistentCache/Users");
    let owner = format!("spotify:user:{user}:rootlist");
    let mut key = KIND.to_vec();
    key.push(u8::try_from(owner.len()).ok().filter(|n| *n < 128)?);
    key.extend_from_slice(owner.as_bytes());
    key.push(b'#');
    let folders = std::fs::read_dir(users).ok()?.flatten();
    let newest = folders.filter_map(|f| find(&f.path().join("primary.ldb"), &key)).max_by_key(|f| f.0)?;
    Some(tree(&items(&newest.1?)?))
}

/// Range à plat : les marques de début et de fin de dossier s'emboîtent.
fn tree(uris: &[String]) -> Vec<Node> {
    let mut open: Vec<(String, Vec<Node>)> = vec![(String::new(), Vec::new())];
    let close = |open: &mut Vec<(String, Vec<Node>)>| {
        if open.len() > 1
            && let Some((name, inside)) = open.pop()
            && let Some((_, around)) = open.last_mut()
        {
            around.push(Node::Folder(name, inside));
        }
    };
    for uri in uris {
        if let Some(id) = uri.strip_prefix("spotify:playlist:") {
            if let Some((_, inside)) = open.last_mut() {
                inside.push(Node::List(id.to_owned()));
            }
        } else if let Some(group) = uri.strip_prefix("spotify:start-group:")
            && open.len() < DEEPEST
        {
            let name = group.split_once(':').map_or("", |(_, name)| name);
            open.push((crate::library::decode(&name.replace('+', " ")), Vec::new()));
        } else if uri.starts_with("spotify:end-group:") {
            close(&mut open);
        }
    }
    while open.len() > 1 {
        close(&mut open);
    }
    open.pop().map(|(_, all)| all).unwrap_or_default()
}

/// Adresses de la liste, dans l'ordre : champ 5 (contenu), 3 (élément), 1 (adresse).
fn items(message: &[u8]) -> Option<Vec<String>> {
    let mut uris = Vec::new();
    for contents in fields(message, 5)? {
        for item in fields(contents, 3)? {
            for uri in fields(item, 1)? {
                uris.push(String::from_utf8(uri.to_vec()).ok()?);
            }
        }
    }
    (!uris.is_empty()).then_some(uris)
}

/// Champs `wanted` d'un message Protocol Buffers, quand ce sont des suites d'octets.
fn fields(message: &[u8], wanted: u64) -> Option<Vec<&[u8]>> {
    let mut rest = Bytes(message);
    let mut found = Vec::new();
    while !rest.0.is_empty() {
        let tag = rest.number()?;
        match tag & 7 {
            0 => _ = rest.number()?,
            1 => _ = rest.take(8)?,
            2 => {
                let value = rest.sized()?;
                if tag >> 3 == wanted {
                    found.push(value);
                }
            }
            5 => _ = rest.take(4)?,
            _ => return None,
        }
    }
    Some(found)
}

// --- LevelDB ---

/// Une version de la valeur, et son numéro d'ordre. Sans valeur : effacée.
type Version = (u64, Option<Vec<u8>>);

/// Version la plus récente, parmi les tables et le journal.
fn find(base: &Path, key: &[u8]) -> Option<Version> {
    let mut newest: Option<Version> = None;
    for file in std::fs::read_dir(base).ok()?.flatten() {
        let path = file.path();
        let found = match path.extension().and_then(|e| e.to_str()) {
            Some("ldb" | "sst") => table(&path, key),
            Some("log") => std::fs::read(&path).ok().and_then(|data| journal(&data, key)),
            _ => None,
        };
        if let Some(found) = found
            && newest.as_ref().is_none_or(|n| found.0 > n.0)
        {
            newest = Some(found);
        }
    }
    newest
}

/// Cherche dans une table triée, sans la lire en entier.
fn table(path: &Path, key: &[u8]) -> Option<Version> {
    let file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    let mut footer = [0; FOOTER as usize];
    file.read_exact_at(&mut footer, size.checked_sub(FOOTER)?).ok()?;
    if !footer.ends_with(&MAGIC) {
        return None;
    }
    let mut handles = Bytes(&footer);
    handles.number()?;
    handles.number()?;
    let index = block(&file, size, &mut handles)?;
    let mut newest = None;
    for (last, handle) in entries(&index)? {
        let (last, _) = last.split_at_checked(last.len().checked_sub(8)?)?;
        let order = compare(last, key);
        if order.is_lt() {
            continue;
        }
        for (found, value) in entries(&block(&file, size, &mut Bytes(&handle))?)? {
            let (name, tag) = found.split_at_checked(found.len().checked_sub(8)?)?;
            if name == key {
                let tag = u64::from_le_bytes(tag.try_into().ok()?);
                let version = (tag >> 8, (tag & 0xff == 1).then_some(value));
                if newest.as_ref().is_none_or(|n: &Version| version.0 > n.0) {
                    newest = Some(version);
                }
            }
        }
        if order.is_gt() {
            break;
        }
    }
    newest
}

/// Spotify trie ces clés par adresse, sans tenir compte de l'octet de longueur.
fn compare(a: &[u8], b: &[u8]) -> Ordering {
    let address = |key: &[u8]| key.strip_prefix(KIND).map(|rest| rest.get(1..).unwrap_or_default().to_vec());
    match (address(a), address(b)) {
        (Some(a), Some(b)) => a.cmp(&b),
        _ => a.cmp(b),
    }
}

/// Lit et décompresse un bloc, désigné par sa place et sa taille.
fn block(file: &File, size: u64, handle: &mut Bytes) -> Option<Vec<u8>> {
    let (start, length) = (handle.number()?, handle.number()?);
    if length > LARGEST || start.checked_add(length)? >= size {
        return None;
    }
    let mut data = vec![0; length as usize + 1];
    file.read_exact_at(&mut data, start).ok()?;
    match data.pop()? {
        0 => Some(data),
        1 => unsnap(&data),
        _ => None,
    }
}

/// Clés et valeurs d'un bloc. Chaque clé ne note que ce qui change de la précédente.
fn entries(block: &[u8]) -> Option<Vec<(Vec<u8>, Vec<u8>)>> {
    let (rest, count) = block.split_last_chunk::<4>()?;
    let restarts = (u32::from_le_bytes(*count) as usize).checked_mul(4)?;
    let mut rest = Bytes(rest.get(..rest.len().checked_sub(restarts)?)?);
    let mut key: Vec<u8> = Vec::new();
    let mut all = Vec::new();
    while !rest.0.is_empty() {
        let (shared, new, value) = (rest.number()?, rest.number()?, rest.number()?);
        if shared > key.len() as u64 {
            return None;
        }
        key.truncate(shared as usize);
        key.extend_from_slice(rest.take(new)?);
        all.push((key.clone(), rest.take(value)?.to_vec()));
    }
    Some(all)
}

/// Dernières écritures, pas encore rangées dans une table. La fin peut être incomplète.
fn journal(data: &[u8], key: &[u8]) -> Option<Version> {
    let mut newest = None;
    let mut batch = Vec::new();
    for page in data.chunks(32_768) {
        let mut rest = Bytes(page);
        while let Some(&[_, _, _, _, a, b, kind]) = rest.take(7).and_then(|h| h.first_chunk::<7>()) {
            let Some(part) = rest.take(u64::from(u16::from_le_bytes([a, b]))) else { break };
            match kind {
                1 | 2 => batch = part.to_vec(),
                3 | 4 => batch.extend_from_slice(part),
                _ => break,
            }
            if matches!(kind, 1 | 4) {
                newest = writes(&batch, key).or(newest);
            }
        }
    }
    newest
}

/// Dernière écriture de cette clé dans un lot.
fn writes(batch: &[u8], key: &[u8]) -> Option<Version> {
    let mut rest = Bytes(batch);
    let first = u64::from_le_bytes(*rest.take(8)?.first_chunk()?);
    let count = u32::from_le_bytes(*rest.take(4)?.first_chunk()?);
    let mut found = None;
    for turn in 0..u64::from(count) {
        let kind = *rest.take(1)?.first()?;
        let name = rest.sized()?;
        let value = if kind == 1 { Some(rest.sized()?) } else { None };
        if name == key {
            found = Some((first.checked_add(turn)?, value.map(<[u8]>::to_vec)));
        }
    }
    found
}

/// Décompression Snappy.
fn unsnap(data: &[u8]) -> Option<Vec<u8>> {
    let mut rest = Bytes(data);
    let size = rest.number().filter(|n| *n <= LARGEST)? as usize;
    let mut out = Vec::with_capacity(size);
    while !rest.0.is_empty() {
        let tag = u64::from(*rest.take(1)?.first()?);
        let (length, back) = match tag & 3 {
            0 => {
                let short = tag >> 2;
                let length = if short < 60 { short } else { rest.little(short - 59)? };
                out.extend_from_slice(rest.take(length + 1)?);
                if out.len() > size {
                    return None;
                }
                continue;
            }
            1 => ((tag >> 2 & 7) + 4, (tag >> 5) << 8 | rest.little(1)?),
            2 => ((tag >> 2) + 1, rest.little(2)?),
            _ => ((tag >> 2) + 1, rest.little(4)?),
        };
        let from = out.len().checked_sub(back as usize).filter(|_| back > 0)?;
        if out.len() + length as usize > size {
            return None;
        }
        // La copie peut recouvrir ce qu'elle écrit : octet par octet.
        for i in from..from + length as usize {
            out.push(out[i]);
        }
    }
    (out.len() == size).then_some(out)
}

/// Lecture prudente : rien ne dépasse jamais.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, count: u64) -> Option<&'a [u8]> {
        let (part, rest) = self.0.split_at_checked(usize::try_from(count).ok()?)?;
        self.0 = rest;
        Some(part)
    }

    fn little(&mut self, count: u64) -> Option<u64> {
        Some(self.take(count)?.iter().rev().fold(0, |all, b| all << 8 | u64::from(*b)))
    }

    /// Entier à longueur variable.
    fn number(&mut self) -> Option<u64> {
        let mut all = 0;
        for shift in (0..64).step_by(7) {
            let byte = u64::from(*self.take(1)?.first()?);
            all |= (byte & 127) << shift;
            if byte < 128 {
                return Some(all);
            }
        }
        None
    }

    fn sized(&mut self) -> Option<&'a [u8]> {
        let size = self.number()?;
        self.take(size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(id: &str) -> Node {
        Node::List(id.into())
    }

    #[test]
    fn emboite_les_dossiers() {
        let uris = [
            "spotify:playlist:a",
            "spotify:start-group:1:Chr%C3%A9tiens+FR",
            "spotify:start-group:2:Autre",
            "spotify:playlist:b",
            "spotify:end-group:2",
            "spotify:playlist:c",
            "spotify:end-group:1",
            "spotify:end-group:9",
            "spotify:playlist:d",
            "spotify:start-group:3:Jamais fini",
        ]
        .map(String::from);
        let inside = vec![Node::Folder("Autre".into(), vec![list("b")]), list("c")];
        let expected = [
            list("a"),
            Node::Folder("Chrétiens FR".into(), inside),
            list("d"),
            Node::Folder("Jamais fini".into(), vec![]),
        ];
        assert_eq!(tree(&uris), expected);
    }

    #[test]
    fn trie_comme_spotify() {
        assert!(compare(b"!pl#slc#$spotify:track:a#", b"!pl#slc# spotify:user:b#").is_lt());
        assert!(compare(b"!pl#zz#", b"!pl#slc# spotify:user:b#").is_gt());
        assert!(compare(b"!pl#slc#", b"!pl#slc# spotify:user:b#").is_lt());
    }

    #[test]
    fn decompresse() {
        // « abcd », puis une copie de 8 octets, 4 en arrière.
        assert_eq!(unsnap(&[12, 12, b'a', b'b', b'c', b'd', 0x11, 4]).as_deref(), Some(&b"abcdabcdabcd"[..]));
        assert_eq!(unsnap(&[12, 12, b'a', b'b', b'c', b'd', 0x11, 5]), None);
        assert_eq!(unsnap(&[200, 200, 200]), None);
    }

    #[test]
    fn garde_la_derniere_ecriture_du_journal() {
        let record = |first: u8, value: &[u8]| {
            let mut batch = vec![first, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 1, b'k', value.len() as u8];
            batch.extend_from_slice(value);
            let mut all = vec![0, 0, 0, 0, batch.len() as u8, 0, 1];
            all.extend(batch);
            all
        };
        let data = [record(5, b"vieux"), record(6, b"neuf")].concat();
        assert_eq!(journal(&data, b"k"), Some((6, Some(b"neuf".to_vec()))));
        assert_eq!(journal(&data[..data.len() - 1], b"k"), Some((5, Some(b"vieux".to_vec()))));
        assert_eq!(journal(&data, b"x"), None);
    }

    /// N'importe quels octets : une réponse ou rien, jamais un plantage.
    #[test]
    fn resiste_au_desordre() {
        let mut seed = 1u32;
        for length in 0..3000 {
            let data: Vec<u8> = (0..length % 97)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (seed >> 24) as u8
                })
                .collect();
            let _ = (unsnap(&data), entries(&data), items(&data), journal(&data, b""), writes(&data, b""));
        }
    }
}
