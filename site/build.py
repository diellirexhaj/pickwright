"""Puts the website together: the page plus the files of the latest release.

    python site/build.py <folder with the release files> <version> <output folder>
"""

import shutil
import sys
from pathlib import Path

FILES = {
    "windows": ("x86_64-pc-windows-msvc.zip", "pickwright-windows.zip"),
    "mac": ("aarch64-apple-darwin.tar.gz", "pickwright-mac.tar.gz"),
    "linux": ("x86_64-unknown-linux-gnu.tar.gz", "pickwright-linux.tar.gz"),
}


def main(release: Path, version: str, out: Path) -> None:
    here = Path(__file__).parent
    (out / "download").mkdir(parents=True, exist_ok=True)
    words = {"version": version.removeprefix("v")}
    for system, (ending, name) in FILES.items():
        # A missing file stops here, and the website stays as it was.
        source = release / f"pickwright-{version}-{ending}"
        shutil.copyfile(source, out / "download" / name)
        words[f"size-{system}"] = f"{source.stat().st_size / 1e6:.0f} MB"
    page = (here / "index.html").read_text(encoding="utf-8")
    for key, value in words.items():
        page = page.replace("{{" + key + "}}", value)
    assert "{{" not in page, "a placeholder is left on the page"
    (out / "index.html").write_text(page, encoding="utf-8", newline="\n")
    for file in here.iterdir():
        if file.suffix in {".webp", ".jpg", ".svg", ".woff2"}:
            shutil.copyfile(file, out / file.name)


if __name__ == "__main__":
    main(Path(sys.argv[1]), sys.argv[2], Path(sys.argv[3]))
