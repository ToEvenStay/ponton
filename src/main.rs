//! Ponton : des panneaux dans l'espace libre à côté du Dock. Premier amarré : Spotify.

mod app;
mod backdrop;
mod board;
mod dock;
mod lang;
mod layout;
mod library;
mod login;
mod panel;
mod picker;
#[cfg(debug_assertions)]
mod sample;
mod settings;
mod shelf;
mod spotify;

use lang::t;

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--version" | "-V") => println!("ponton {}", env!("CARGO_PKG_VERSION")),
        Some("--dock") => println!("{:#?}", dock::read(app::main_thread())),
        Some("--help" | "--aide" | "-h") => {
            println!("ponton          {}", t("ouvre l'application", "open the app"));
            println!(
                "ponton --dock   {}",
                t("décrit le Dock vu par Ponton", "describe the Dock as Ponton sees it")
            );
        }
        #[cfg(debug_assertions)]
        Some("--draw") => {
            let mut files = std::env::args().skip(2);
            let target = files.next().unwrap_or_else(|| "planche.png".into());
            sample::draw(app::main_thread(), &target, files.next().as_deref());
        }
        _ => app::run(),
    }
}
