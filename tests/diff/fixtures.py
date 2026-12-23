# SPDX-License-Identifier: GPL-3.0-or-later
# Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
# Copyright (c) 2026 Rayek

"""Writes the cases of tests/diff (see README.md) into tests/diff/build/: each case's JSON and its home folder.

    python3.14 tests/diff/fixtures.py

Game records and ReShade.ini name absolute paths, so the fixtures name diff.py's sandbox (/tmp/drl-diff-<uid>) of the
user who runs this. The real shader compilers, the AutoHDR add-on and the RenoDX wiki's list are downloaded once into
~/.cache/deckyreshade-diff (the pinned files checked by their SHA-256), so only the network cases go online.
"""

import hashlib
import json
import os
import shutil
import struct
import sys
import tempfile
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
sys.path.insert(0, str(REPO / "tests"))
from _pe import make_pe  # noqa: E402

BUILD = HERE / "build"
CACHE = Path.home() / ".cache" / "deckyreshade-diff"
SANDBOX = Path(tempfile.gettempdir()) / f"drl-diff-{os.getuid()}"
HOME = SANDBOX / "home"
NAME = "DeckyReshade"
STEAM = ".local/share/Steam"
FUTURE = 4102444800  # 2100-01-01: the daily checks of the offline cases are not due
FXC2 = "https://raw.githubusercontent.com/mozilla/fxc2/9aba9b11079303d5577e0e3eb455f4d00f3b5946/dll/"
AUTOHDR = "https://github.com/EndlesslyFlowering/AutoHDR-ReShade/releases/download/2025.06.04/"
PINNED = {
    "d3dcompiler_47.64.dll": (FXC2 + "d3dcompiler_47.dll",
                              "4432bbd1a390874f3f0a503d45cc48d346abc3a8c0213c289f4b615bf0ee84f3"),
    "d3dcompiler_47.32.dll": (FXC2 + "d3dcompiler_47_32.dll",
                              "2ad0d4987fc4624566b190e747c9d95038443956ed816abfd1e2d389b5ec0851"),
    "AutoHDR.addon64": (AUTOHDR + "AutoHDR.addon64", "e4fc8cb75e6ff5315179eff0cfdbd3386f333a2d2d4911ee199094c887ae8a10"),
    "AutoHDR.addon32": (AUTOHDR + "AutoHDR.addon32", "189f09998d7767cf164443f4e5e7bd3af3c16c412ffbfa90bc9e94dd4d559e54"),
}
RENODX = "https://raw.githubusercontent.com/wiki/clshortfuse/renodx/Mods.md"
WINE_TIME = r"(?<=DllOverrides\]) \d+"
ALPHA = make_pe(64, ["KERNEL32.dll", "d3d11.dll"], b"x" * 3000)


def write(path, data=b"x", mode=None):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data if isinstance(data, bytes) else data.encode())
    if mode is not None:
        path.chmod(mode)


def cached(name):
    """A pinned file from the cache, downloaded and checked the first time."""
    path = CACHE / name
    url, sha = PINNED[name]
    if not path.is_file() or hashlib.sha256(path.read_bytes()).hexdigest() != sha:
        CACHE.mkdir(parents=True, exist_ok=True)
        with urllib.request.urlopen(url, timeout=60) as r:
            data = r.read()
        if hashlib.sha256(data).hexdigest() != sha:
            raise SystemExit(f"{url}: unexpected SHA-256")
        path.write_bytes(data)
    return path.read_bytes()


def renodx_mods():
    """The RenoDX wiki's mod list as 1.1.0 parses it, fetched once (kept as it was, so the cases stay the same)."""
    path = CACHE / "renodx-mods.json"
    if not path.is_file():
        sys.path.insert(0, str(Path.home() / "reshade-1.1.0"))
        import reshade_renodx
        CACHE.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(reshade_renodx.fetch_list()))
    return json.loads(path.read_text())


def acf(steam, appid, name, installdir):
    write(steam / "steamapps" / f"appmanifest_{appid}.acf",
          f'"AppState"\n{{\n\t"appid"\t\t"{appid}"\n\t"name"\t\t"{name}"\n\t"installdir"\t\t"{installdir}"\n}}\n')


def shortcuts(path, entries):
    data = b"\x00shortcuts\0"
    for i, entry in enumerate(entries):
        data += b"\x00" + str(i).encode() + b"\0"
        for key, value in entry.items():
            if key == "appid":
                data += b"\x02appid\0" + struct.pack("<I", value)
            else:
                data += b"\x01" + key.encode() + b"\0" + value.encode() + b"\0"
        data += b"\x08"
    write(path, data + b"\x08\x08")


def user_reg(prefix, extra=""):
    write(prefix / "pfx/user.reg",
          "WINE REGISTRY Version 2\n;; All keys relative to \\\\User\\\\S-1-5-21-0-0-0-1000\n\n#arch=win64\n\n"
          "[Software\\\\Wine\\\\DllOverrides] 1700000000\n#time=1da0000000000000\n\"d3dx9_43\"=\"native,builtin\"\n"
          + extra, 0o644)


def library(home):
    """A Steam library: Direct3D 9/11/12, OpenGL and Vulkan games, a Unity game, an Unreal game, a native game, a
    shortcut, Steam's own tools and a manifest whose folder leads out of the library."""
    steam = home / STEAM
    apps = steam / "steamapps"
    common = apps / "common"
    write(apps / "libraryfolders.vdf", f'"libraryfolders"\n{{\n"0"\n{{\n"path"\t\t"{HOME / STEAM}"\n}}\n}}\n')
    acf(steam, 100, "Alpha Centauri", "Alpha")
    write(common / "Alpha/alpha.exe", ALPHA)
    write(common / "Alpha/tools/CrashReport.exe", make_pe(64, ["KERNEL32.dll"]))
    write(common / "Alpha/EasyAntiCheat/settings.json", "{}")
    write(common / "Alpha/readme.txt", "hello")
    acf(steam, 200, "Alice: Madness Returns", "Alice Madness Returns")
    write(common / "Alice Madness Returns/Binaries/Win32/AliceMadness.exe", make_pe(32, ["d3d9.dll", "KERNEL32.dll"]))
    acf(steam, 300, "Gamma GL", "Gamma")
    write(common / "Gamma/gamma.exe", make_pe(64, ["OPENGL32.dll"]))
    user_reg(apps / "compatdata/300")
    acf(steam, 310, "Gamma Two", "GammaTwo")
    write(common / "GammaTwo/gamma2.exe", make_pe(64, ["opengl32.dll"]))
    acf(steam, 320, "Gamma Own", "GammaOwn")
    write(common / "GammaOwn/own.exe", make_pe(32, ["opengl32.dll"]))
    user_reg(apps / "compatdata/320",
             "\n[Software\\\\Wine\\\\AppDefaults\\\\own.exe\\\\DllOverrides] 1700000001\n\"opengl32\"=\"builtin\"\n")
    acf(steam, 400, "Abiotic Factor", "AbioticFactor")
    write(common / "AbioticFactor/AbioticFactor/Binaries/Win64/AbioticFactor-Win64-Shipping.exe",
          make_pe(64, ["d3d12.dll"]))
    write(common / "AbioticFactor/AbioticFactor/Content/Paks/x.pak")
    write(common / "AbioticFactor/AbioticFactor.exe", make_pe(64, ["KERNEL32.dll"]))
    user_reg(apps / "compatdata/400")
    write(apps / "compatdata/400/pfx/drive_c/users/steamuser/AppData/Local/AbioticFactor/Saved/Config/Windows/"
                 "Engine.ini", "[Core.System]\r\nPaths=../../../Engine/Content\r\n", 0o644)
    acf(steam, 500, "Native Game", "Native")
    write(common / "Native/native.x86_64", b"\x7fELF")
    acf(steam, 600, "Vulkan Game", "Vulkan")
    write(common / "Vulkan/vk.exe", make_pe(64, ["vulkan-1.dll"]))
    acf(steam, 700, "Hades Unity", "HadesU")
    write(common / "HadesU/HadesU.exe", make_pe(64, ["UnityPlayer.dll"]))
    write(common / "HadesU/UnityPlayer.dll", make_pe(64, ["OPENGL32.dll"], b"..D3D11.DLL.."))
    # the game's own files where ReShade goes: a DLL is a refusal, the compiler is set aside and put back, ReShade.ini is
    # changed in place and stays
    write(common / "HadesU/dxgi.dll", make_pe(64, ["KERNEL32.dll"], b"the game's dxgi"), 0o755)
    write(common / "Gamma/ReShade.ini", "[GENERAL]\nPresetPath=.\\mine.ini\n", 0o640)
    write(common / "Gamma/d3dcompiler_47.dll", b"the game's compiler", 0o444)
    acf(steam, 800, "Proton 9.0", "Proton 9.0")
    write(common / "Proton 9.0/proton", "#!/bin/sh\n")
    acf(steam, 900, "Escape", "../..")
    acf(steam, 950, "No Folder", "Missing")
    write(home / "Games/Epsilon/eps.exe", make_pe(64, ["dxgi.dll"]))
    write(home / "Games/Epsilon/eps launcher.exe", make_pe(32, ["KERNEL32.dll"]))
    shortcuts(steam / "userdata/1/config/shortcuts.vdf", [
        {"appid": 3000000001, "AppName": "Epsilon", "Exe": f'"{HOME / "Games/Epsilon/eps.exe"}"'},
        {"appid": 3000000002, "AppName": "Heroic", "Exe": '"/usr/bin/heroic"'},
    ])
    write(home / "plugin/plugin.json", (REPO / "plugin.json").read_bytes())


def data(home, reshade=True, renodx=True, autohdr=True):
    """The plugin's downloads as 1.1.0 keeps them: a ReShade build (stand-in DLLs: only their presence is checked),
    the real compilers and AutoHDR add-on, shader packages and the RenoDX list."""
    root = home / "homebrew/data" / NAME
    settings = home / "homebrew/settings" / NAME
    if reshade:
        for build in ("6.8.0-addon", "6.7.3-addon"):
            for bits in (32, 64):
                write(root / f"reshade/{build}/ReShade{bits}.dll", make_pe(bits, [], build.encode()), 0o644)
        for name in PINNED:
            if autohdr or name.startswith("d3d"):
                write(root / "reshade" / name, cached(name), 0o644)
        write(settings / "reshade.json", json.dumps({"version": "6.8.0", "addon": True, "latest": "6.8.0",
                                                     "check_error": "", "checked_at": FUTURE}), 0o600)
    shaders = {"standard-effects": ["Shaders/DisplayDepth.fx", "Shaders/UIMask.fx", "Textures/UIMask.png"]}
    if autohdr:
        shaders["advancedautohdr-by-pumbo"] = ["Shaders/AdvancedAutoHDR.fx"]
    for files in shaders.values():
        for f in files:
            write(root / "shaders" / f, f"// {f}\n", 0o644)
    write(root / "shaders/index.json", json.dumps(shaders), 0o644)
    if renodx:
        mods = renodx_mods()
        write(root / "renodx.json", json.dumps({"mods": mods, "fetched_at": FUTURE, "error": "", "format": 4}), 0o644)
    write(settings / "settings.json", json.dumps({"addon": True, "version": "6.8.0", "use_launch_options": False}),
          0o600)


def case(name, home_name, steps, **extra):
    body = {"name": NAME, "home": f"{home_name}/home", "env": {"DECKY_PLUGIN_DIR": str(HOME / "plugin")},
            "steps": steps, "ignore_keys": ["enabled_at", "plugin"], "ignore": [WINE_TIME], **extra}
    (BUILD / f"{name}.json").write_text(json.dumps(body, indent=1) + "\n")


def call(name, *args):
    return {"call": name, "args": list(args)}


def refusals():
    """Wrong, missing and extra arguments and every refusal before anything changes."""
    return [
        call("get_state", 1),
        call("set_setting", "nope", True), call("set_setting", "addon", 1), call("set_setting", ["addon"], True),
        call("set_setting", "addon"), call("set_setting", "addon", True),
        call("set_version", "nope"), call("set_version", 5), call("set_version", ["6.8.0"]), call("set_version"),
        call("get_game", 999), call("get_game", "100"), call("get_game", [1]), call("get_game", 100.0),
        call("get_game", True), call("get_game"), call("get_game", 100, "nope.exe"), call("get_game", 100, 5),
        call("get_game", 100, "", "No Such Mod"), call("get_game", 100, "", "Alice: Madness Returns"),
        call("get_game", 100, "", "", 1),
        call("enable_game", 999, "x.exe", "dxgi", False, ""),
        call("enable_game", 100, "alpha.exe", "vulkan", False, ""),
        call("enable_game", 100, "alpha.exe", 5, False, ""),
        call("enable_game", 100, "alpha.exe", "d3d9", True, ""),
        call("enable_game", 100, "alpha.exe", "dxgi", False, "No Such Mod"),
        call("enable_game", 100, "alpha.exe", "dxgi", True, "Alice: Madness Returns"),
        call("enable_game", 100, "../Gamma/gamma.exe", "dxgi", False, ""),
        call("enable_game", 100, "missing.exe", "dxgi", False, ""),
        call("enable_game", 100, "readme.txt", "dxgi", False, ""),
        call("enable_game", 100, 5, "dxgi", False, ""),
        call("enable_game", 100, ["alpha.exe"], "dxgi", False, ""),
        call("enable_game", 100, "alpha.exe", "dxgi", False),
        call("enable_game", 310, "gamma2.exe", "opengl32", False, ""),
        call("enable_game", 400, "AbioticFactor/Binaries/Win64/AbioticFactor-Win64-Shipping.exe", "d3d10", False, ""),
        call("disable_game", 999), call("disable_game", "x"), call("disable_game", [1]), call("disable_game"),
        call("session_started", 999), call("session_started", [1]), call("session_started", "100"),
        call("session_ended", 999), call("session_ended", 100), call("session_ended", None),
        call("set_package", "standard-effects", True), call("set_package", "x"),
        call("get_logs", 999), call("get_logs", 100, "../../x"), call("get_logs", 100, 5), call("get_logs", [1]),
        call("perform_update"),
    ]


def main_case():
    base = BUILD / "main"
    home = base / "home"
    library(home)
    data(home)
    enable = [
        call("enable_game", 100, "alpha.exe", "d3d11", True, ""),
        call("enable_game", 200, "Binaries/Win32/AliceMadness.exe", "d3d9", False, ""),
        call("enable_game", 300, "gamma.exe", "opengl32", False, ""),
        call("enable_game", 320, "own.exe", "opengl32", False, ""),
        call("enable_game", 700, "HadesU.exe", "dxgi", True, ""),
        call("enable_game", 3000000001, "eps.exe", "dxgi", False, ""),
        call("enable_game", 400, "AbioticFactor/Binaries/Win64/AbioticFactor-Win64-Shipping.exe", "d3d12", False, ""),
    ]
    case("main", "main", [
        call("scan_games"),
        call("get_state"),
        call("get_renodx_mods"), call("get_renodx_mods", 1),
        *[call("get_game", a) for a in (100, 200, 300, 310, 320, 400, 500, 600, 700, 3000000001)],
        *refusals(),
        *enable,
        call("get_state"),
        *[call("get_game", a) for a in (100, 200, 300, 700, 3000000001)],
        # the same again changes nothing; another API is undone and set up anew
        call("enable_game", 100, "alpha.exe", "d3d11", True, ""),
        call("enable_game", 100, "alpha.exe", "dxgi", False, ""),
        call("enable_game", 100, "alpha.exe", "dxgi", True, ""),
        call("set_version", "6.8.0"),
        call("set_setting", "addon", True),
        call("set_setting", "use_launch_options", True),
        call("enable_game", 310, "gamma2.exe", "opengl32", False, ""),
        call("set_setting", "use_launch_options", False),
        call("session_started", 100), call("session_ended", 100),
        call("session_started", 100), call("session_ended", 100),
        call("session_started", 100.0), call("session_ended", 100),
        call("session_started", 3000000001), call("session_ended", 3000000001),
        call("get_logs"), call("get_logs", 100), call("get_logs", 600, "vk.exe"), call("get_logs", 3000000001, ""),
        call("remove_data"),
        call("get_state"),
        *[call("disable_game", a) for a in (100, 200, 300, 310, 320, 400, 700, 3000000001, 100)],
        call("get_state"),
        {"lifecycle": "unload"},
        call("update_reshade"),
        call("get_state"),
    ])
    # the same without turning the games off: the files left in the game folders are compared, the record of games
    # set up by its text (the time each was turned on left out)
    case("enabled", "main", [call("scan_games"), *enable, call("get_state")],
         ignore=[WINE_TIME, r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ"], ignore_keys=["enabled_at", "plugin", "sha256"])


def damaged_case():
    """A damaged record of games set up without a good copy (every change refused), damaged settings, an
    unreadable shader index, no ReShade yet."""
    base = BUILD / "damaged"
    home = base / "home"
    library(home)
    data(home, reshade=False, renodx=False)
    settings = home / "homebrew/settings" / NAME
    write(settings / "manifest.json", "{not json", 0o600)
    write(settings / "settings.json", '{"addon": "yes", "version": "9.9.9", "use_launch_options": 1}', 0o600)
    write(home / "homebrew/data" / NAME / "shaders/index.json", '{"a": 5}', 0o644)
    write(home / "homebrew/data" / NAME / "renodx.json", json.dumps(
        {"mods": [{"name": "Alpha Centauri", "status": "working", "files": {"64": "https://evil.example/x.addon64",
                                                                             "32": RENODX}}],
         "fetched_at": FUTURE, "format": 4, "error": ""}), 0o644)
    write(settings / "reshade.json", json.dumps({"checked_at": FUTURE}), 0o600)
    case("damaged", "damaged", [
        call("scan_games"), call("get_state"), call("get_game", 100),
        call("enable_game", 100, "alpha.exe", "d3d11", False, ""),
        call("disable_game", 100), call("session_started", 100), call("remove_data"),
        call("get_renodx_mods"), call("get_logs", 100), call("get_state"),
    ], ignore=[r"\.corrupt-[\w.-]+"])


def byhand_case():
    """Files edited by hand, still whole: another order and layout, keys no version writes, an App ID with a zero,
    a switch as 0, a whole number as 1.0. Each kind of change is made once; whatever it does not touch stays."""
    base = BUILD / "byhand"
    home = base / "home"
    library(home)
    data(home)
    settings = home / "homebrew/settings" / NAME
    common, there = home / STEAM / "steamapps/common", HOME / STEAM / "steamapps/common"
    ours, compiler = make_pe(64, [], b"6.8.0-addon"), cached("d3dcompiler_47.64.dll")

    def sha(data):
        return hashlib.sha256(data).hexdigest()

    write(common / "Alpha/d3d11.dll", ours, 0o644)
    write(common / "Alpha/d3dcompiler_47.dll", compiler, 0o644)
    write(common / "Gamma/opengl32.dll", ours, 0o644)
    (common / "Gamma/d3dcompiler_47.dll").rename(common / "Gamma/d3dcompiler_47.dll.deckyreshade-backup")
    write(common / "HadesU/d3d11.dll", ours, 0o644)
    user_reg(home / STEAM / "steamapps/compatdata/300",
             "\n[Software\\\\Wine\\\\AppDefaults\\\\gamma.exe\\\\DllOverrides] 1700000001\n"
             "\"opengl32\"=\"native,builtin\"\n")
    manifest = {
        "0100": {"note": "mine", "missed": 1.0, "api": "d3d11", "bits": 64, "exe": "alpha.exe", "autohdr": 0,
                 "files": {"notes.txt": "0" * 64, "d3d11.dll": sha(ours), "d3dcompiler_47.dll": sha(compiler)},
                 "target_dir": str(there / "Alpha"), "name": "Alpha, renamed", "enabled_at": "2026-12-01T10:00:00Z",
                 "backups": {}, "later": {"a": [1, None]}},
        "300": {"name": "Gamma GL", "target_dir": str(there / "Gamma"), "exe": "gamma.exe", "api": "opengl32", "bits": 64,
                "files": {"opengl32.dll": sha(ours)}, "wine": {
                    "prefix": str(HOME / STEAM / "steamapps/compatdata/300"), "exe": "gamma.exe", "dll": "opengl32"},
                "backups": {"d3dcompiler_47.dll": sha(b"the game's compiler")}, "enabled_at": "2026-12-01T10:00:00Z"},
        "700": {"enabled_at": "2026-12-01T10:00:00Z", "name": "Hades Unity", "target_dir": str(there / "HadesU"),
                "exe": "HadesU.exe", "api": "d3d11", "bits": 64, "files": {"d3d11.dll": sha(ours)}, "later": 1},
    }
    write(settings / "manifest.json", json.dumps(manifest), 0o600)
    write(settings / "settings.json",
          '{"later": [1], "use_launch_options": false,\n\n "version": "6.8.0", "addon": true}', 0o600)
    case("byhand", "byhand", [
        call("scan_games"), call("get_state"), call("get_game", 100), call("get_game", 300), call("get_game", 700),
        call("session_started", 100), call("session_ended", 100),
        call("disable_game", 300),
        call("enable_game", 700, "HadesU.exe", "d3d11", True, ""),
        call("set_setting", "use_launch_options", True),
        call("get_state"),
    ], ignore=[WINE_TIME, r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ"], ignore_keys=["enabled_at", "plugin"])


def recovered_case():
    """The record of games set up comes back from its last good copy; settings saved by an older version."""
    base = BUILD / "recovered"
    home = base / "home"
    library(home)
    data(home)
    settings = home / "homebrew/settings" / NAME
    target = HOME / STEAM / "steamapps/common/Alpha"
    game = home / STEAM / "steamapps/common/Alpha"
    # set up by 1.1.0, then the user swapped its d3d11.dll for another: that one stays
    ours = make_pe(64, [], b"6.8.0-addon")
    write(game / "d3d11.dll", b"the user's own d3d11", 0o644)
    write(game / "d3dcompiler_47.dll", cached("d3dcompiler_47.64.dll"), 0o644)
    write(game / "ReShade.log", "x | INFO | ReShade version '6.8.0' \nx | ERROR | effect failed\n", 0o644)
    good = {"100": {"name": "Alpha Centauri", "install_dir": str(target), "target_dir": str(target),
                    "exe": "alpha.exe", "bits": 64, "api": "d3d11",
                    "files": {"d3d11.dll": hashlib.sha256(ours).hexdigest(),
                              "d3dcompiler_47.dll": PINNED["d3dcompiler_47.64.dll"][1]},
                    "enabled_at": "2026-12-01T10:00:00Z"},
            "777": {"name": "Gone", "install_dir": str(HOME / "gone"), "target_dir": str(HOME / "gone"),
                    "exe": "gone.exe", "bits": 64, "api": "dxgi", "files": {}}}
    write(settings / "manifest.json", "{broken", 0o600)
    write(settings / "manifest.json.last-good", json.dumps(good), 0o600)
    # a fixed version: with "latest" the Rust side would download the newer ReShade at the start
    write(settings / "settings.json", '{"addon": false, "version": "6.8.0"}', 0o600)
    case("recovered", "recovered", [
        call("scan_games"), call("get_state"), call("get_game", 100), call("session_started", 100),
        call("session_ended", 100), call("disable_game", 777), call("disable_game", 100), call("get_state"),
    ], ignore=[WINE_TIME, r"\.corrupt-[\w.-]+"])


def network_case():
    """Real downloads from the same sources as 1.1.0: ReShade from reshade.me, the compilers, AutoHDR, ReShade's
    shader list and packages, the RenoDX list and two RenoDX add-ons (one through GitHub's API), the plugin's own
    update check. Needs the network; each side downloads everything."""
    base = BUILD / "network"
    home = base / "home"
    library(home)
    settings = home / "homebrew/settings" / NAME
    write(settings / "settings.json", "{}", 0o600)
    case("network", "network", [
        call("scan_games"),
        call("get_state"),
        call("enable_game", 100, "alpha.exe", "d3d11", False, ""),
        call("setup", True, "nope", True),
        call("get_state"),
        call("refresh_renodx"),
        call("get_renodx_mods"),
        call("get_game", 200), call("get_game", 400),
        call("enable_game", 100, "alpha.exe", "d3d11", True, ""),
        call("enable_game", 200, "Binaries/Win32/AliceMadness.exe", "d3d9", False, "Alice: Madness Returns"),
        call("enable_game", 400, "AbioticFactor/Binaries/Win64/AbioticFactor-Win64-Shipping.exe", "d3d12", False,
             "Abiotic Factor (Unreal Engine Extended)"),
        call("get_state"),
        call("get_game", 400),
        call("set_setting", "addon", False),
        call("set_setting", "addon", True),
        call("load_packages"),
        call("set_package", "otisfx-by-otis-inf", True),
        call("set_package", "otisfx-by-otis-inf", False),
        call("set_package", "sweetfx-by-ceejay-dk", False),
        call("set_package", "nope", True),
        call("update_shaders"),
        call("set_version", "6.7.3"),
        call("set_version", "latest"),
        call("check_reshade"),
        call("update_reshade", True),
        call("check_for_updates"),
        call("get_state"),
        *[call("disable_game", a) for a in (100, 200, 400)],
        call("remove_data"),
        call("get_state"),
    ], ignore_keys=["enabled_at", "plugin", "checked_at", "fetched_at"],
        ignore=[WINE_TIME, r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ"])


def main():
    shutil.rmtree(BUILD, ignore_errors=True)
    BUILD.mkdir()
    for make in (main_case, damaged_case, byhand_case, recovered_case, network_case):
        make()
    print(f"cases in {BUILD} for the sandbox {SANDBOX}")


main()
