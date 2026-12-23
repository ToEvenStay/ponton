#!/usr/bin/env python3
"""Fabrique les pages française et anglaise à partir de modele.html.

Dans le modèle, [[français||English]] donne un texte par langue. Les fichiers liés
reçoivent leur empreinte en paramètre : le navigateur ne garde jamais une vieille version.
"""
import hashlib, pathlib, re

here = pathlib.Path(__file__).parent
public = here / "public"
model = (here / "modele.html").read_text()

def stamp(match):
    file = public / match[1].lstrip("/")
    return f"{match[1]}?v={hashlib.sha256(file.read_bytes()).hexdigest()[:8]}"

for index, target in enumerate(["index.html", "en/index.html"]):
    page = re.sub(r"\[\[(.*?)\|\|(.*?)\]\]", lambda m: m[index + 1], model, flags=re.S)
    page = re.sub(r"(/(?:style\.css|demo\.js|og-\w+\.png))(?=\")", stamp, page)
    (public / target).write_text(page)

lost = public / "404.html"
lost.write_text(re.sub(r"(/style\.css)(?:\?v=\w+)?(?=\")", stamp, lost.read_text()))
