#!/usr/bin/env python3
"""Checks the README hero against the website home hero.

    python3 scripts/hero-sync.py [--live]

Reads the site from ../skiff-web/index.html when that repo is beside this
one, else from https://skiff.solutionscay.com/. --live always reads the
live site. The headline and the tagline must match the site. Every hero image
must be a file in this repo. Exits 1 on a fault.
"""
import re
import sys
import urllib.request
from html.parser import HTMLParser
from pathlib import Path

SITE = "https://skiff.solutionscay.com/"
ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT.parent / "skiff-web" / "index.html"


def site_html(live):
    if not live and SOURCE.exists():
        return SOURCE.read_text(), str(SOURCE)
    req = urllib.request.Request(SITE, headers={"User-Agent": "skiff-hero-sync"})
    with urllib.request.urlopen(req, timeout=20) as r:
        return r.read().decode(), SITE


class Hero(HTMLParser):
    def __init__(self, *, readme=False):
        super().__init__()
        self.readme = readme
        self.depth = 0
        self.found = False
        self.words = {}
        self.field = None
        self.images = []

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if not self.readme and tag == "div":
            if self.depth:
                self.depth += 1
            elif not self.found and "hero" in attrs.get("class", "").split():
                self.depth = 1
                self.found = True
        if not (self.readme or self.depth):
            return
        if tag in ("h1", "h3", "p"):
            field = "tagline" if tag == "p" else "headline"
            if field not in self.words:
                self.field = field
                self.words[field] = []
        if tag == "img":
            self.images.append(attrs.get("src", ""))
        if tag == "source" or (tag == "img" and "srcset" in attrs):
            for candidate in attrs.get("srcset", "").split(","):
                parts = candidate.split()
                self.images.append(parts[0] if parts else "")

    def handle_endtag(self, tag):
        if tag == "div" and self.depth:
            self.depth -= 1
        if tag in ("h1", "h3", "p"):
            self.field = None

    def handle_data(self, data):
        if self.field:
            self.words[self.field].extend(data.split())

    def text(self, field):
        return " ".join(self.words.get(field, []))


def main():
    html, origin = site_html("--live" in sys.argv)
    site = Hero()
    site.feed(html)
    if not site.found:
        print(f"no hero in {origin}")
        return 1
    for field in ("headline", "tagline"):
        if not site.text(field):
            print(f"no hero {field} in {origin}")
            return 1

    readme = (ROOT / "README.md").read_text()
    block = re.search(r"<!-- hero:.*?-->(.*?)<!-- /hero -->", readme, re.S)
    if not block:
        print("no hero block in README.md")
        return 1
    ours = Hero(readme=True)
    ours.feed(block[1])
    drift = False
    for field in ("headline", "tagline"):
        if ours.text(field) != site.text(field):
            print(f"{field}: README {ours.text(field)!r} != site {site.text(field)!r}")
            drift = True
    for image in ours.images or [""]:
        path = (ROOT / image).resolve()
        if "://" in image or Path(image).is_absolute() or not path.is_relative_to(ROOT) or not path.is_file():
            print(f"hero image: {image!r} is not a file in this repo")
            drift = True
    if drift:
        return 1
    print(f"README hero matches {origin}; images exist: {', '.join(ours.images)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
