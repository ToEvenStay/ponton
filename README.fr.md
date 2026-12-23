# Ponton

Petite app macOS native, écrite en Rust, qui se sert de l'espace vide à côté du Dock.
Premier amarré : Spotify, avec sa pochette, ses commandes et son volume.

![Le panneau Spotify de Ponton à gauche d'un Dock](docs/ponton.png)

**[ponton.toevenstay.com](https://ponton.toevenstay.com)** · [English](README.md)

## Installer

macOS 14.4 ou plus récent, Apple Silicon, avec l'app Spotify :

```sh
curl -fsSL https://ponton.toevenstay.com/install.sh | sh
```

Ou téléchargez [Ponton.dmg](https://github.com/ToEvenStay/ponton/releases/latest/download/Ponton.dmg)
et glissez Ponton dans Applications. L'app n'a pas de certificat Apple payant : macOS
bloque donc la première ouverture d'une copie téléchargée par un navigateur. Autorisez-la
dans Réglages Système, Confidentialité et sécurité, « Ouvrir quand même ».

Cliquez ensuite sur « Relier Spotify » dans le panneau et acceptez la demande de macOS.
C'est la seule autorisation : ni accessibilité, ni enregistrement de l'écran. Après une
mise à jour, macOS peut la redemander : sans certificat payant, il prend chaque version
pour une nouvelle app.

## Ce qu'elle fait

- **Écouter** : précédent, pause, suivant. Cliquez dans la barre pour avancer dans le
  morceau, ou sur la pochette pour ouvrir Spotify.
- **Volume** : avec la barre, en cliquant sur le haut-parleur pour couper le son, ou à la
  molette n'importe où sur le panneau. C'est le volume de Spotify, pas celui du Mac.
- **Place** : à gauche ou à droite du Dock ; contre lui, au milieu de l'espace libre ou au
  bord de l'écran. Le menu est dans la barre des menus, ou au clic droit sur le panneau.
- **S'adapter** : quand le Dock s'allonge, le panneau se décale et retire ce qui ne tient
  plus : le volume, puis le titre, puis les boutons.

| Dock | Ponton |
| --- | --- |
| En bas | À côté, à la même hauteur |
| À gauche ou à droite | Au-dessus ou en dessous, à la verticale : pochette et boutons |
| Masqué automatiquement | Apparaît et disparaît avec lui |
| App en plein écran | Caché, comme le Dock |

Pas de compte, pas de statistiques. Ponton parle à l'app Spotify de votre Mac, et ne se
connecte qu'aux serveurs d'images de Spotify, pour la pochette.

## Limites

- macOS n'offre rien de public pour savoir où est le Dock. Ponton passe par des fonctions
  privées du système : elle ne peut pas être sur l'App Store, et une mise à jour de macOS
  peut la casser.
- macOS ne réserve pas l'espace à côté du Dock quand celui-ci se masque ou se trouve sur un
  côté : le panneau flotte alors au-dessus des fenêtres.
- Ponton n'est pas lié à Spotify, marque de Spotify AB.

## Compiler

    cargo test
    ./paquet/creer-app.sh            # dist/Ponton.dmg
    ./paquet/creer-app.sh --local    # dist/Ponton.app, signée par votre certificat

Il faut [Rust](https://rustup.rs) et les outils en ligne de commande de Xcode. Avec
`--local`, macOS garde l'autorisation d'une compilation à l'autre. Le rôle de chaque
fichier est dans le [README anglais](README.md#build).

## Licence

[MIT](LICENSE)
