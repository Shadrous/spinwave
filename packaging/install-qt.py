"""Install an official Qt desktop SDK into OUT_DIR.

Usage: python3 packaging/install-qt.py OUT_DIR VERSION
"""
from pathlib import Path
import subprocess
import sys
import tempfile
import urllib.request
import xml.etree.ElementTree as ET

out = Path(sys.argv[1]).resolve()
version = sys.argv[2]
v = version.replace(".", "")
root = "https://download.qt.io/online/qtsdkrepository"
if sys.platform == "darwin":
    repo = f"{root}/mac_x64/desktop/qt6_{v}/qt6_{v}"
    name = f"qt.qt6.{v}.clang_64"
    modules = {"qtbase", "qtdeclarative", "qtsvg"}
else:
    repo = f"{root}/windows_x86/desktop/qt6_{v}/qt6_{v}_msvc2022_64"
    name = f"qt.qt6.{v}.win64_msvc2022_64"
    modules = None

with urllib.request.urlopen(f"{repo}/Updates.xml", timeout=60) as response:
    index = ET.parse(response)
package = next(p for p in index.findall("PackageUpdate") if p.findtext("Name") == name)
package_version = package.findtext("Version")
archives = [name.strip() for name in package.findtext("DownloadableArchives", "").split(",") if name.strip()]
if modules is not None:
    archives = [name for name in archives if name.split("-", 1)[0] in modules]
    if {name.split("-", 1)[0] for name in archives} != modules:
        raise RuntimeError("The Qt index is missing one or more required modules")
if not archives:
    raise RuntimeError(f"{name} lists no archives")

out.mkdir(parents=True, exist_ok=True)
with tempfile.TemporaryDirectory() as tmp:
    for archive in archives:
        print("Qt:", archive, flush=True)
        path = Path(tmp) / archive
        urllib.request.urlretrieve(f"{repo}/{name}/{package_version}{archive}", path)
        if sys.platform == "darwin":
            subprocess.run(["tar", "-xf", path, "-C", out], check=True)
        else:
            subprocess.run(["7z", "x", "-y", "-bso0", f"-o{out}", path], check=True)
