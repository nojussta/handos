#!/usr/bin/env python3
"""Check upstream external dependencies (iDriveDeck and Bavarian SSH APK) for updates."""

import hashlib
import json
import os
import re
import urllib.request
from pathlib import Path

MANIFEST_PATH = Path("config/external_deps.json")
NBT_APPS_RS_PATH = Path("libs/core/src/nbt_apps.rs")


def fetch_latest_github_release(repo: str) -> tuple[str, str]:
    url = f"https://api.github.com/repos/{repo}/releases/latest"
    headers = {
        "Accept": "application/vnd.github+json",
        "User-Agent": "handos-external-deps-checker",
    }
    token = os.environ.get("GITHUB_TOKEN")
    if token:
        headers["Authorization"] = f"Bearer {token}"

    req = urllib.request.Request(url, headers=headers)
    with urllib.request.urlopen(req, timeout=30) as resp:
        data = json.loads(resp.read().decode("utf-8"))
    tag = data["tag_name"]
    html_url = data.get("html_url") or f"https://github.com/{repo}/releases/tag/{tag}"
    return tag, html_url


def fetch_apk_metadata(url: str) -> tuple[str, str, str]:
    req = urllib.request.Request(
        url,
        headers={"User-Agent": "handos-external-deps-checker"},
    )
    hasher = hashlib.sha256()
    with urllib.request.urlopen(req, timeout=60) as resp:
        etag = resp.headers.get("ETag", "").strip()
        last_modified = resp.headers.get("Last-Modified", "").strip()
        while True:
            chunk = resp.read(65536)
            if not chunk:
                break
            hasher.update(chunk)
    return hasher.hexdigest(), etag, last_modified


def update_nbt_apps_release_url(new_release_url: str) -> bool:
    content = NBT_APPS_RS_PATH.read_text(encoding="utf-8")
    pattern = r'(pub const IDRVEDECK_RELEASE_URL: &str =\s*\n\s*")[^"]+(";)'
    replacement = rf"\g<1>{new_release_url}\g<2>"
    updated, count = re.subn(pattern, replacement, content, count=1)
    if count == 0:
        raise RuntimeError("Could not locate IDRVEDECK_RELEASE_URL in libs/core/src/nbt_apps.rs")
    if updated != content:
        NBT_APPS_RS_PATH.write_text(updated, encoding="utf-8")
        return True
    return False


def main() -> None:
    manifest = json.loads(MANIFEST_PATH.read_text(encoding="utf-8"))
    changes: list[str] = []

    # 1. Check inotbarnacle/iDriveDeck latest GitHub release
    idrive = manifest["idrive_deck"]
    latest_tag, latest_url = fetch_latest_github_release(idrive["repo"])
    if latest_tag != idrive["tag"]:
        old_tag = idrive["tag"]
        idrive["tag"] = latest_tag
        idrive["release_url"] = latest_url
        update_nbt_apps_release_url(latest_url)
        changes.append(f"iDriveDeck: `{old_tag}` -> `{latest_tag}` ({latest_url})")

    # 2. Check Bavarian SSH Android APK
    apk = manifest["bavarian_ssh_android_apk"]
    sha256, etag, last_modified = fetch_apk_metadata(apk["url"])
    if sha256 != apk["sha256"]:
        old_sha = apk["sha256"] or "(unset)"
        apk["sha256"] = sha256
        apk["etag"] = etag
        apk["last_modified"] = last_modified
        changes.append(
            f"bavarian-ssh-client-android.apk: sha256 `{old_sha[:12]}` -> `{sha256[:12]}` "
            "(review vendored libbavarian_client_android.so / UniFFI bindings if needed)"
        )

    if changes:
        MANIFEST_PATH.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")

    updated = "true" if changes else "false"
    summary = "\n".join(f"- {c}" for c in changes) if changes else "No upstream updates detected."
    print(summary)

    github_output = os.environ.get("GITHUB_OUTPUT")
    if github_output:
        with open(github_output, "a", encoding="utf-8") as f:
            f.write(f"updated={updated}\n")
            f.write("summary<<EOF\n")
            f.write(summary + "\n")
            f.write("EOF\n")


if __name__ == "__main__":
    main()
