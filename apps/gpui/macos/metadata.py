"""Write the macOS bundle metadata and Sparkle enclosure from the same version."""

import plistlib
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "scripts/gpui"))
from updater_key import public_key

BASE = "https://github.com/solutionscay/skiff/releases/download/"
MINIMUM = "12.0"
SPARKLE = "http://www.andymatuschak.org/xml-namespaces/sparkle"


def info(version, mode):
    name = "Skiff" if mode == "draft" else "Skiff Test"
    bundle = dict(
        CFBundleName=name,
        CFBundleDisplayName=name,
        CFBundleIdentifier="com.solutionscay.skiff.gpui",
        CFBundleExecutable="skiff-gpui",
        CFBundleIconFile="icon.icns",
        CFBundlePackageType="APPL",
        CFBundleInfoDictionaryVersion="6.0",
        CFBundleShortVersionString=version,
        CFBundleVersion=version,
        LSMinimumSystemVersion=MINIMUM,
        NSHighResolutionCapable=True,
        NSPrincipalClass="NSApplication",
    )
    if mode == "draft":
        bundle.update(
            SUFeedURL=BASE + "gpui-channel/appcast.xml",
            SUPublicEDKey=public_key(),
            SUEnableAutomaticChecks=True,
            SUScheduledCheckInterval=3600,
            SUAutomaticallyUpdate=True,
        )
    else:
        bundle["CFBundleIdentifier"] += ".test"
    plistlib.dump(bundle, sys.stdout.buffer)


def appcast(version, archive, signature):
    ET.register_namespace("sparkle", SPARKLE)
    rss = ET.Element("rss", version="2.0")
    channel = ET.SubElement(rss, "channel")
    ET.SubElement(channel, "title").text = "Skiff"
    item = ET.SubElement(channel, "item")
    ET.SubElement(item, "title").text = f"Skiff {version}"
    ET.SubElement(item, f"{{{SPARKLE}}}version").text = version
    ET.SubElement(item, f"{{{SPARKLE}}}shortVersionString").text = version
    ET.SubElement(item, f"{{{SPARKLE}}}minimumSystemVersion").text = MINIMUM
    enclosure = ET.SubElement(
        item, "enclosure", url=f"{BASE}gpui-v{version}/{archive.name}",
        length=str(archive.stat().st_size), type="application/octet-stream",
    )
    enclosure.set(f"{{{SPARKLE}}}edSignature", signature)
    ET.ElementTree(rss).write(sys.stdout.buffer, encoding="utf-8", xml_declaration=True)


if __name__ == "__main__":
    if sys.argv[1] == "info":
        info(sys.argv[2], sys.argv[3])
    elif sys.argv[1] == "appcast":
        appcast(sys.argv[2], Path(sys.argv[3]), sys.argv[4])
    else:
        sys.exit("Expected info or appcast")
