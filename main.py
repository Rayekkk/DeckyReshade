# SPDX-License-Identifier: BSD-3-Clause
# Copyright (c) 2026 Rayek

"""DeckyReshade - ReShade for Steam and non-Steam games under Proton, set up from Gaming Mode.

ReShade (reshade_release) and shader packages (reshade_shaders) are downloaded once into the plugin's data folder;
each game gets the ReShade DLL for its executable and API plus a ReShade.ini pointing at the shared shaders
(reshade_install). Launch options are not needed: Proton loads ReShade from the game folder by itself, and the
APIs it does not cover get a Wine setting in the game's prefix. Long downloads run one at a time as a "job" the panel polls. Every step is logged
(decky.logger), and reshade_diag turns the logs into what the panel shows when something fails.

Every RPC answers {"ok", "error"?, "state"?, ...} (DeckyKit D2, dk_rpc). A failed job also stays in state.job.error,
which the panel shows until the user dismisses it.
"""

import asyncio
import json
import os
import shutil
import sys
import threading
import time

import decky

PLUGIN_DIR = os.path.dirname(os.path.abspath(__file__))
if PLUGIN_DIR not in sys.path:
    sys.path.insert(0, PLUGIN_DIR)

import dk_fs  # noqa: E402
import dk_rpc  # noqa: E402
import dk_update  # noqa: E402
import reshade_diag  # noqa: E402
import reshade_games  # noqa: E402
import reshade_install  # noqa: E402
import reshade_release  # noqa: E402
import reshade_renodx  # noqa: E402
import reshade_shaders  # noqa: E402

try:
    with open(os.path.join(PLUGIN_DIR, "plugin.json"), encoding="utf-8") as _f:
        VERSION = json.load(_f)["version"]
except (OSError, ValueError, KeyError):
    VERSION = "0.0.0"
REPOSITORY = "Rayekkk/DeckyReshade"
# addon: ReShade's add-on build (AutoHDR, depth add-ons; ReShade blocks it in online games); version: "latest" (the
# newest version whose sums the plugin knows, kept up to date) or one of reshade_release.VERSIONS; use_launch_options:
# the user puts ReShade's line into each game's launch options (copied from the panel) and the plugin leaves Wine alone.
DEFAULT_SETTINGS = {"addon": True, "version": "latest", "use_launch_options": False}
CHECK_EVERY = 24 * 3600
RENODX_FORMAT = 4  # 2: engine-wide mods, 3: notes without the engine, 4: Engine.ini and settings; older: fetched again
AUTOHDR_PACKAGE = "advancedautohdr-by-pumbo"  # the effect that turns SDR into HDR, from ReShade's package list
# Failures whose text is written for the user; anything else is shown by its type only (its text may hold a path).
EXPECTED = (reshade_install.InstallError, reshade_release.ReleaseError, reshade_renodx.RenoDXError,
            reshade_shaders.ShaderError)
dk_rpc.end_listener_at_eof(decky)  # else Decky 3.3.1 may SIGKILL a stop (DeckyKit DECKY-PITFALLS §1)
_ready = asyncio.Event()
rpc = dk_rpc.boundary(decky.logger, _ready)


def _data_dir():
    return getattr(decky, "DECKY_PLUGIN_RUNTIME_DIR", decky.DECKY_PLUGIN_SETTINGS_DIR)


def _home():
    return getattr(decky, "DECKY_USER_HOME", os.path.expanduser("~"))


def _steam_root():
    return os.path.join(_home(), ".local", "share", "Steam")


def _message(e):
    return str(e) if isinstance(e, EXPECTED) else f"Unexpected error ({type(e).__name__}). Details are in the Decky log."


def _log_failure(what, e):
    """From an except block: a refusal (an expected error of our own, with no error under it) as a warning; anything
    else, a failed write included, with its traceback."""
    if isinstance(e, EXPECTED) and e.__cause__ is None:
        decky.logger.warning(f"{what}: {e}")
    else:
        decky.logger.exception(what)


def _read_json(path):
    """One of the plugin's own JSON files, {} when it is missing or cannot be read (dk_fs recovers a damaged one)."""
    try:
        loaded = dk_fs.load_json(path, {}, validate=dk_fs.require_object)
    except OSError as e:
        decky.logger.error(f"{os.path.basename(path)} could not be read: {dk_fs.shown(e)}")
        return {}
    if loaded.status in ("recovered", "lost"):
        decky.logger.warning(f"{os.path.basename(path)} {loaded.status}: {loaded.detail}")
    return loaded.value


def _newer(a, b):
    """Whether version a is newer than version b (False when either is missing)."""
    return bool(a and b and reshade_release.version_tuple(a) > reshade_release.version_tuple(b))


def _load_settings(path):
    saved = _read_json(path)
    settings = {k: saved[k] if type(saved.get(k)) is type(v) else v for k, v in DEFAULT_SETTINGS.items()}
    if settings["version"] != "latest" and settings["version"] not in reshade_release.VERSIONS:
        settings["version"] = "latest"
    return settings


class Plugin:
    async def _main(self):
        try:
            # what every RPC and _unload rely on comes first, before anything that can fail
            self.lock = asyncio.Lock()
            self.settings_lock = asyncio.Lock()  # settings change during jobs too, so not under self.lock
            self.job = {"task": "", "error": ""}
            self.stopping = threading.Event()  # set by _unload: downloads in flight stop, no job starts
            self.cancel = self.stopping.is_set
            self.tasks = set()
            self.packages = None  # the shader package list, loaded when needed
            self.games, self.scanned = [], False
            self.sessions = {}  # appid -> session start (epoch s)
            self.renodx, self.renodx_match = {}, {}  # appid -> mod, for the library
            self.updates = dk_update.Updates(
                repo=REPOSITORY, folder="DeckyReshade", plugin_name="DeckyReshade", package_name="deckyreshade",
                current=VERSION, home=_home(), required=(*dk_update.REQUIRED, "reshade_install.py"),
                max_expanded=64 << 20, max_members=512, logger=decky.logger)
            self.reshade_root = os.path.join(_data_dir(), "reshade")
            self.shaders_root = os.path.join(_data_dir(), "shaders")
            self.renodx_root = os.path.join(_data_dir(), "renodx")
            self.settings_path = os.path.join(decky.DECKY_PLUGIN_SETTINGS_DIR, "settings.json")
            # {"version", "addon"}: the ReShade build games use; {"latest", "checked_at", "check_error"}: reshade.me
            self.release_path = os.path.join(decky.DECKY_PLUGIN_SETTINGS_DIR, "reshade.json")
            # the RenoDX wiki's mod list, kept between restarts: {"mods", "fetched_at", "error", "format"}
            self.renodx_path = os.path.join(_data_dir(), "renodx.json")
            self.manifest = reshade_install.Manifest(os.path.join(decky.DECKY_PLUGIN_SETTINGS_DIR, "manifest.json"))
            self.settings, self.release = dict(DEFAULT_SETTINGS), {}
            for path in (self.reshade_root, self.shaders_root, self.renodx_root, decky.DECKY_PLUGIN_SETTINGS_DIR):
                os.makedirs(path, exist_ok=True)
            self.settings = _load_settings(self.settings_path)
            self.release = _read_json(self.release_path)
            self.renodx = _read_json(self.renodx_path)
            for mod in self.renodx.get("mods") or []:  # a list saved before the author check: their files only
                mod["files"] = {b: u for b, u in mod.get("files", {}).items() if reshade_renodx.trusted(u)}
            if self.manifest.recovered:
                decky.logger.warning(f"manifest.json: {self.manifest.recovered}")
            if self.manifest.problem:
                decky.logger.error(f"manifest.json: {self.manifest.problem}")
                self.job["error"] = self.manifest.problem
            decky.logger.info(f"DeckyReshade {VERSION} on {reshade_diag.os_release()}: settings={self.settings} "
                              f"reshade={self.release.get('version')} addon={self.release.get('addon')} "
                              f"games set up={len(self.manifest.entries)}")
        finally:
            _ready.set()  # also after a failure: calls then answer instead of waiting
        self._spawn(self.scan_games())
        if time.time() - self.renodx.get("fetched_at", 0) > CHECK_EVERY or self.renodx.get("format") != RENODX_FORMAT:
            self._spawn(self.refresh_renodx())
        if self._installed() and self.settings["version"] == "latest" and \
                time.time() - self.release.get("checked_at", 0) > CHECK_EVERY:
            self._spawn(self.update_reshade(quiet=True))

    def _spawn(self, coroutine):
        task = asyncio.create_task(coroutine)
        self.tasks.add(task)
        task.add_done_callback(self.tasks.discard)

    # ---- state -------------------------------------------------------------------------------------------------

    def _installed(self):
        """The ReShade version games use, when its files are all there."""
        version = self.release.get("version")
        if not isinstance(version, str):
            return None
        folder = os.path.join(self.reshade_root, reshade_release.variant(version, self.release.get("addon", False)))
        return version if reshade_release.is_complete(folder) else None

    def _autohdr_ready(self, packages=None):
        """packages: the installed shader packages, when the caller already has them."""
        packages = reshade_shaders.installed(self.shaders_root) if packages is None else packages
        return all(os.path.isfile(reshade_release.autohdr_path(self.reshade_root, b)) for b in (32, 64)) and \
            AUTOHDR_PACKAGE in packages

    def _sources(self, api, bits, autohdr=False, renodx_file=None, version=None, addon=None):
        version = version or self.release["version"]
        addon = self.release.get("addon", False) if addon is None else addon
        sources = {f"{api}.dll": reshade_release.dll_path(self.reshade_root, version, addon, bits),
                   reshade_install.COMPILER: reshade_release.compiler_path(self.reshade_root, bits)}
        if autohdr:
            sources[f"AutoHDR.addon{bits}"] = reshade_release.autohdr_path(self.reshade_root, bits)
        if renodx_file:
            sources[renodx_file] = os.path.join(self.renodx_root, renodx_file)
        return sources

    def _match_renodx(self):
        mods = self.renodx.get("mods") or []
        tables = reshade_renodx.index(mods)
        self.renodx_match = {g["appid"]: m for g in self.games if (m := reshade_renodx.match(g["name"], mods, tables))}

    def _mod(self, name):
        return next((m for m in self.renodx.get("mods") or [] if m["name"] == name), None)

    def _state(self):
        latest, installed, known = self.release.get("latest"), self._installed(), reshade_release.FALLBACK
        packages = reshade_shaders.installed(self.shaders_root)  # read once: the panel polls this during downloads
        return {
            "version": VERSION,
            "home": _home(),  # the About page shows a saved update as ~/…
            # latest: what reshade.me offers; known: the newest version this plugin can check and install;
            # newer_than_known: a release that comes with a plugin update
            "reshade": {"installed": installed, "addon": self.release.get("addon", False), "latest": latest,
                        "known": known, "newer_than_known": latest if _newer(latest, known) else None,
                        "update_available": self.settings["version"] == "latest" and _newer(known, installed),
                        "check_error": self.release.get("check_error", ""),
                        "versions": reshade_release.VERSIONS, "autohdr_ready": self._autohdr_ready(packages)},
            "job": dict(self.job),
            "settings": dict(self.settings),
            "launch_options": {api: reshade_install.launch_options(api) for api in reshade_games.APIS},
            "renodx": {"count": len(self.renodx.get("mods") or []), "fetched_at": self.renodx.get("fetched_at", 0),
                       "error": self.renodx.get("error", "")},
            "scanned": self.scanned,
            "games": [{"appid": g["appid"], "name": g["name"], "nonsteam": g.get("nonsteam", False),
                       "renodx": (self.renodx_match.get(g["appid"]) or {}).get("status")}
                      for g in self.games],
            "enabled": [{"appid": a, "name": e["name"], "api": e["api"], "exe": e["exe"], "bits": e["bits"],
                         "autohdr": bool(e.get("autohdr")), "renodx": e.get("renodx", "")}
                        for a, e in sorted(self.manifest.entries.items(), key=lambda i: i[1]["name"].lower())],
            "shaders": {"installed": packages, "packages": self.packages},
        }

    @rpc
    async def get_state(self) -> dict:
        return dk_rpc.ok(await asyncio.to_thread(self._state))  # polled during jobs: its file reads stay off the loop

    async def _save_settings(self, **changes):
        """The settings with changes, written first: memory changes only once the file has them."""
        async with self.settings_lock:  # each write starts from what the one before it saved
            settings = {**self.settings, **changes}
            await asyncio.to_thread(dk_fs.write_json, self.settings_path, settings)
            self.settings = settings
        decky.logger.info(f"settings: {changes}")

    def _save_release(self):
        dk_fs.write_json(self.release_path, self.release)

    def _settings_failed(self, e):
        decky.logger.error(f"settings not saved: {e}")
        return dk_rpc.fail(f"The settings could not be saved ({dk_fs.shown(e)}).", self._state())

    @rpc
    async def set_setting(self, key: str, value: bool) -> dict:
        if key not in ("addon", "use_launch_options") or not isinstance(value, bool):
            return dk_rpc.fail("Unknown setting.", self._state())
        before = self.settings[key]
        try:
            await self._save_settings(**{key: value})
        except OSError as e:
            return self._settings_failed(e)
        if key == "addon" and self._installed() and value != self.release.get("addon", False):
            return await self._undo_if_failed(
                await self._job("Switching ReShade build…", self._switch_build, self.release["version"], value),
                **{key: before})
        return dk_rpc.ok(self._state())

    async def _undo_if_failed(self, result, **before):
        """A switch whose download failed (offline, busy) puts the setting back, so the panel shows what games use."""
        if not result["ok"]:
            try:
                await self._save_settings(**before)
            except OSError as e:
                decky.logger.error(f"settings not put back: {e}")
            result["state"] = self._state()
        return result

    @rpc
    async def set_version(self, version: str) -> dict:
        """"latest" (kept up to date) or one of the known versions, which then stays until changed."""
        if version != "latest" and version not in reshade_release.VERSIONS:
            return dk_rpc.fail("That ReShade version is not offered.", self._state())
        before = self.settings["version"]
        try:
            await self._save_settings(version=version)
        except OSError as e:
            return self._settings_failed(e)
        if not self._installed():
            return dk_rpc.ok(self._state())
        return await self._undo_if_failed(await self._job("Switching ReShade version…", self._apply_version),
                                          version=before)

    @rpc
    async def scan_games(self) -> dict:
        self.games = await asyncio.to_thread(reshade_games.all_games, _steam_root())
        self._match_renodx()
        self.scanned = True
        if not self.manifest.problem:  # a game moved to another library or uninstalled since it was set up
            async with self.lock:
                try:
                    changed = await asyncio.to_thread(reshade_install.follow_moved, self.manifest, self.games,
                                                      _steam_root())
                except (reshade_install.InstallError, OSError) as e:
                    changed = [f"games set up not checked against the library: {e}"]
            for change in changed:
                decky.logger.info(f"library: {change}")
        decky.logger.info(f"library: {len(self.games)} game(s), "
                          f"{sum(1 for g in self.games if g.get('nonsteam'))} of them non-Steam, "
                          f"{len(self.renodx_match)} with a RenoDX mod")
        return dk_rpc.ok(self._state())

    @rpc
    async def refresh_renodx(self) -> dict:
        """Load the RenoDX wiki's mod list again (also once a day at startup). A failure keeps the old list, with the
        reason in state.renodx.error."""
        try:
            mods = await asyncio.to_thread(reshade_renodx.fetch_list, self.cancel)
            self.renodx = {"mods": mods, "fetched_at": time.time(), "error": "", "format": RENODX_FORMAT}
            decky.logger.info(f"RenoDX list: {len(mods)} mods, {sum(1 for m in mods if m['files'])} installable")
        except reshade_renodx.RenoDXError as e:
            decky.logger.warning(f"RenoDX list: {e}")
            self.renodx = {**self.renodx, "error": str(e)}
        try:
            await asyncio.to_thread(dk_fs.write_json, self.renodx_path, self.renodx)
        except OSError as e:
            decky.logger.error(f"RenoDX list not saved: {e}")
        self._match_renodx()
        decky.logger.info(f"RenoDX: {len(self.renodx_match)} game(s) in the library have a mod")
        return dk_rpc.ok(self._state())

    @rpc
    async def get_renodx_mods(self) -> dict:
        """Every mod that can be installed from here, for picking one by hand."""
        mods = [{"name": m["name"], "status": m["status"]} for m in self.renodx.get("mods") or [] if m["files"]]
        return dk_rpc.ok(mods=sorted(mods, key=lambda m: m["name"].lower()))

    # ---- jobs: one download at a time, errors kept for the panel ----------------------------------------------

    async def _job(self, label, work, *args, quiet=False):
        """Run work in a thread as the one job the panel follows (state.job). A failure is answered and also kept in
        state.job.error (not when quiet: the startup auto-update)."""
        if self.stopping.is_set():
            return dk_rpc.fail("DeckyReshade is stopping.", self._state())
        if self.job["task"]:
            return dk_rpc.fail(f"Wait for “{self.job['task']}” to finish.", self._state())
        self.job = {"task": label, "error": ""}
        decky.logger.info(f"job started: {label}")
        try:
            async with self.lock:
                await asyncio.to_thread(work, *args)
            self.job = {"task": "", "error": ""}
            decky.logger.info(f"job done: {label}")
            return dk_rpc.ok(self._state())
        except Exception as e:  # any failure must end the job, or the panel would wait for it forever
            _log_failure(f"job failed: {label}", e)
            self.job = {"task": "", "error": "" if quiet else _message(e)}
            return dk_rpc.fail(_message(e), self._state())

    def _switch_build(self, version, addon):
        """Fetch one ReShade build, move every game to it, keep only it on disk."""
        reshade_release.fetch(self.reshade_root, version, addon, self.cancel)
        reshade_release.fetch_compilers(self.reshade_root, self.cancel)
        refreshed = reshade_install.refresh(
            self.manifest, lambda e: self._sources(e["api"], e["bits"], e.get("autohdr"), e.get("renodx_file"),
                                                   version, addon))
        self.release.update(version=version, addon=addon)
        self._save_release()
        reshade_release.prune(self.reshade_root, {reshade_release.variant(version, addon)})
        decky.logger.info(f"ReShade {reshade_release.variant(version, addon)} in use, {refreshed} game(s) updated")

    def _check(self):
        """Ask reshade.me for its version; None when it cannot be told (remembered for the panel)."""
        try:
            latest = reshade_release.latest_version(self.cancel)
        except reshade_release.ReleaseError as e:
            decky.logger.warning(f"version check: {e}")
            self.release.update(check_error=str(e), checked_at=time.time())
            self._save_release()
            return None
        decky.logger.info(f"version check: reshade.me offers {latest}")
        self.release.update(latest=latest, check_error="", checked_at=time.time())
        self._save_release()
        return latest

    def _target_version(self):
        if self.settings["version"] != "latest":
            return self.settings["version"]
        self._check()  # only tells the panel about a newer release; installed is always a version with known sums
        return reshade_release.FALLBACK

    def _apply_version(self):
        self._switch_build(self._target_version(), self.settings["addon"])

    def _ensure_packages(self):
        if self.packages is None:
            self.packages = reshade_shaders.fetch_list(self.cancel)
        return self.packages

    def _ensure_autohdr(self):
        """The AutoHDR add-on and the AdvancedAutoHDR effect, downloaded the first time a game uses them."""
        reshade_release.fetch_autohdr(self.reshade_root, self.cancel)
        if AUTOHDR_PACKAGE not in reshade_shaders.installed(self.shaders_root):
            package = next((p for p in self._ensure_packages() if p["id"] == AUTOHDR_PACKAGE), None)
            if not package:
                raise reshade_shaders.ShaderError("ReShade's package list no longer has AdvancedAutoHDR.")
            reshade_shaders.install(self.shaders_root, package, self.cancel)

    def _setup(self, autohdr):
        """First setup: ReShade, the compiler, the default shaders and, when asked for, AutoHDR."""
        self._apply_version()
        if not reshade_shaders.installed(self.shaders_root):
            for package in self._ensure_packages():
                if package["default"] or package["required"]:
                    reshade_shaders.install(self.shaders_root, package, self.cancel)
        if autohdr:
            self._ensure_autohdr()

    def _update(self):
        """Move every game to the newest version with known sums (a plugin update brings new ones); reshade.me is
        asked only so the panel can tell about a release that is not installable yet."""
        if self.settings["version"] != "latest":
            return
        self._check()
        installed, known = self._installed(), reshade_release.FALLBACK
        if installed and reshade_release.version_tuple(known) > reshade_release.version_tuple(installed):
            self._switch_build(known, self.release.get("addon", False))

    @rpc
    async def setup(self, addon: bool, version: str, autohdr: bool) -> dict:
        """The first-run wizard's choices: build, version, AutoHDR."""
        try:
            await self._save_settings(addon=bool(addon),
                                      version=version if version in reshade_release.VERSIONS else "latest")
        except OSError as e:
            return self._settings_failed(e)
        decky.logger.info(f"setup: addon={addon} version={self.settings['version']} autohdr={autohdr}")
        return await self._job("Downloading ReShade…", self._setup, bool(autohdr and addon))

    @rpc
    async def check_reshade(self) -> dict:
        """Only look at reshade.me; the panel then offers the update."""
        await asyncio.to_thread(self._check)
        return dk_rpc.ok(self._state())

    @rpc
    async def update_reshade(self, quiet: bool = False) -> dict:
        """Check reshade.me and move every game to the newest ReShade with known sums; also the startup
        auto-update (quiet)."""
        return await self._job("Checking for a new ReShade…", self._update, quiet=quiet)

    @rpc
    async def load_packages(self) -> dict:
        """The shader package list (ReShade's own), loaded as a job like any other download."""
        return await self._job("Loading the shader package list…", self._ensure_packages)

    @rpc
    async def set_package(self, pid: str, on: bool) -> dict:
        package = next((p for p in self.packages or [] if p["id"] == pid), None)
        if not package:
            return dk_rpc.fail("That shader package is not in the list any more.", self._state())
        if on:
            return await self._job(f"Downloading {package['name']}…", reshade_shaders.install, self.shaders_root,
                                   package, self.cancel)
        return await self._job(f"Removing {package['name']}…", reshade_shaders.remove, self.shaders_root, pid)

    def _update_shaders(self):
        for package in self._ensure_packages():
            if package["id"] in reshade_shaders.installed(self.shaders_root):
                reshade_shaders.install(self.shaders_root, package, self.cancel)

    @rpc
    async def update_shaders(self) -> dict:
        return await self._job("Updating shaders…", self._update_shaders)

    def _remove_data(self):
        if self.manifest.problem:  # which games still use the files is unknown: their ReShade.ini point at them
            raise reshade_install.InstallError(self.manifest.problem)
        if self.manifest.entries:
            raise reshade_install.InstallError("Turn ReShade off in all games first; they still use these files.")
        for path in (self.reshade_root, self.shaders_root, self.renodx_root):
            shutil.rmtree(path, ignore_errors=True)
            os.makedirs(path, exist_ok=True)
        self.release = {}
        self._save_release()
        self.packages = None

    @rpc
    async def remove_data(self) -> dict:
        """Delete everything downloaded (ReShade, compiler, add-ons, shaders); the setup wizard shows again."""
        return await self._job("Removing downloaded files…", self._remove_data)

    # ---- games ---------------------------------------------------------------------------------------------------

    def _game(self, appid):
        return next((g for g in self.games if g["appid"] == appid), None)

    @rpc
    async def get_game(self, appid: int, exe: str = "", renodx: str = "") -> dict:
        """What the panel shows for one game: executables, the chosen one, bitness, API, AutoHDR, the RenoDX mod
        (the one installed, else renodx when the user picked one, else the matched one) and ReShade's log."""
        game = self._game(appid)
        if not game:
            return dk_rpc.fail("Game not found; close and reopen this menu to rescan the library.")
        found = await asyncio.to_thread(reshade_games.inspect, game)
        entry = self.manifest.entries.get(appid)
        candidates = found["candidates"]
        chosen = next((c for c in candidates if c["exe"] == (exe or (entry or {}).get("exe"))), None)
        if not chosen and entry:  # set up for an executable no longer offered: still show it
            chosen = {"exe": entry["exe"], "bits": entry["bits"]}
            candidates = [chosen] + candidates
        chosen = chosen or (candidates[0] if candidates else None)
        if not chosen:
            # lasting: the panel shows the reason without Try again (UI.md §4)
            return dk_rpc.fail("No Windows executable found in this game's folder (a native Linux game?).",
                               unsupported=True)
        api, how = await asyncio.to_thread(reshade_games.detect_api, os.path.join(game["install_dir"], chosen["exe"]))
        folder = os.path.dirname(os.path.join(game["install_dir"], chosen["exe"]))
        auto = self.renodx_match.get(appid)
        installed = entry.get("renodx", "") if entry else ""
        mod = self._mod(installed or renodx) if installed or renodx else auto
        return dk_rpc.ok(
            candidates=candidates, exe=chosen["exe"], bits=chosen["bits"], detected_api=api, detected_how=how,
            anticheat=found["anticheat"], enabled=entry is not None, api=entry["api"] if entry else None,
            autohdr=bool(entry and entry.get("autohdr")),
            renodx={"installed": installed, "auto": auto["name"] if auto else "",
                    "mod": {**mod, "files": sorted(mod["files"]),
                            "host": reshade_renodx.host(mod["files"].get(str(chosen["bits"])))} if mod else None},
            log=await asyncio.to_thread(reshade_diag.reshade_log, folder))

    @rpc
    async def enable_game(self, appid: int, exe: str, api: str, autohdr: bool, renodx: str) -> dict:
        """Set ReShade up for one game, with AutoHDR or a RenoDX mod (by its name in the list); when it already is
        with other choices, that is undone first. A RenoDX mod is downloaded again each time (snapshot builds)."""
        game = self._game(appid)
        if not game:
            return dk_rpc.fail("Game not found; close and reopen this menu to rescan the library.")
        if api not in reshade_games.APIS:
            return dk_rpc.fail("Pick the graphics API by hand: Vulkan games are not supported yet.")
        if self.manifest.problem:
            return dk_rpc.fail(self.manifest.problem)
        if not self._installed():
            return dk_rpc.fail("Set up ReShade first.")
        if autohdr and not (self.release.get("addon") and api in reshade_games.DXGI_APIS):
            return dk_rpc.fail("AutoHDR needs the add-on build and a DirectX 10/11/12 game.")
        mod = self._mod(renodx) if renodx else None
        if renodx and not mod:
            return dk_rpc.fail("That RenoDX mod is no longer in the list; refresh it in Settings.")
        if mod and not self.release.get("addon"):
            return dk_rpc.fail("RenoDX needs the add-on build (Settings).")
        if mod and autohdr:
            return dk_rpc.fail("Use RenoDX or AutoHDR, not both: together they tone-map twice.")
        install_dir = os.path.realpath(game["install_dir"])
        path = os.path.realpath(os.path.join(install_dir, exe))
        if not path.startswith(install_dir + os.sep) or not os.path.isfile(path):
            return dk_rpc.fail("That executable is not in the game's folder any more; close and reopen this menu.")
        info = await asyncio.to_thread(reshade_games.pe_info, path)
        if not info:
            return dk_rpc.fail("That file is not a Windows executable.")
        prefix = ""
        if api in reshade_install.WINE_APIS and not self.settings["use_launch_options"]:
            prefix = await asyncio.to_thread(reshade_install.wine_prefix, game, _steam_root())
            if not prefix:
                return dk_rpc.fail("Start the game once first, so Proton makes its Wine prefix; then turn ReShade on.")
        engine_ini = None
        if mod and mod.get("engine_ini"):  # an Unreal Engine game whose RenoDX mod wants HDR on in its Engine.ini
            ini_prefix = prefix or await asyncio.to_thread(reshade_install.wine_prefix, game, _steam_root())
            project = await asyncio.to_thread(reshade_install.unreal_project, install_dir, exe)
            if not project:
                return dk_rpc.fail("This game's Unreal Engine folders are not where DeckyReshade looks for them; "
                                   "add the Engine.ini lines from the RenoDX list by hand.")
            ini = await asyncio.to_thread(reshade_install.engine_ini_path, ini_prefix, project) if ini_prefix else ""
            if not ini:
                return dk_rpc.fail("Start the game once first, so it makes its settings folder; then turn the RenoDX "
                                   "mod on.")
            if await asyncio.to_thread(reshade_install.prefix_in_use, ini_prefix):
                return dk_rpc.fail("Close the game first: it writes its Engine.ini when it exits.")
            engine_ini = {"path": ini, "values": mod["engine_ini"]}
        decky.logger.info(f"enable {appid} '{game['name']}': {exe} {info['bits']}-bit api={api} autohdr={autohdr} "
                          f"renodx={renodx!r} prefix={prefix!r} engine_ini={engine_ini and engine_ini['path']!r}")
        renodx_file = None
        if mod:  # before the lock: a download must not hold up other games, the report or session checks
            decky.logger.info(f"RenoDX: downloading {mod['files'].get(str(info['bits']))}")
            try:
                renodx_file = os.path.basename(await asyncio.to_thread(
                    reshade_renodx.download, mod, info["bits"], self.renodx_root, self.cancel))
            except reshade_renodx.RenoDXError as e:
                decky.logger.warning(f"enable {appid}: {e}")
                return dk_rpc.fail(str(e))
        async with self.lock:
            entry = self.manifest.entries.get(appid)
            try:
                if autohdr:
                    await asyncio.to_thread(self._ensure_autohdr)
                # a renamed RenoDX snapshot counts as a change too, or the old add-on would stay beside the new one
                if entry and (entry["exe"], entry["api"], bool(entry.get("autohdr")), entry.get("renodx", ""),
                              entry.get("renodx_file")) != (exe, api, bool(autohdr), renodx, renodx_file):
                    await asyncio.to_thread(reshade_install.disable, self.manifest, appid)
                await asyncio.to_thread(
                    reshade_install.enable, self.manifest, game, exe, api, info["bits"],
                    self._sources(api, info["bits"], autohdr, renodx_file), self.shaders_root, prefix,
                    reshade_install.autohdr_preset() if autohdr else None, bool(autohdr),
                    settings=(mod or {}).get("settings"), engine_ini=engine_ini)
                self.manifest.entries[appid].update(autohdr=bool(autohdr), renodx=renodx, renodx_file=renodx_file)
                await asyncio.to_thread(self.manifest.save)
            except Exception as e:
                _log_failure(f"enable {appid} failed", e)
                # stopped half way in enable (a new record, files already in the folder): it says which add-ons, as
                # the page does; the old record, untouched or kept by a refused disable, still matches its files
                if (now := self.manifest.entries.get(appid)) is not None and now is not entry:
                    self.manifest.entries[appid].update(autohdr=bool(autohdr), renodx=renodx, renodx_file=renodx_file)
                    try:
                        await asyncio.to_thread(self.manifest.save)
                    except (reshade_install.InstallError, OSError) as saved:
                        decky.logger.warning(f"enable {appid}: record not saved: {saved}")
                return dk_rpc.fail(_message(e))
        decky.logger.info(f"enable {appid} done, wine setting: {self.manifest.entries[appid].get('wine')}")
        return dk_rpc.ok()

    @rpc
    async def disable_game(self, appid: int) -> dict:
        if self.manifest.problem:  # what was put where is unknown: nothing is removed blindly
            return dk_rpc.fail(self.manifest.problem)
        async with self.lock:
            try:
                kept = await asyncio.to_thread(reshade_install.disable, self.manifest, appid)
            except Exception as e:  # the game stays set up
                _log_failure(f"disable {appid} failed", e)
                return dk_rpc.fail(_message(e))
        decky.logger.info(f"disable {appid}: kept={kept}")
        return dk_rpc.ok(kept=kept)

    @rpc
    async def session_started(self, appid: int) -> dict:
        if appid in self.manifest.entries:
            self.sessions[appid] = time.time()
            decky.logger.info(f"session started: {appid}")
        return dk_rpc.ok(managed=appid in self.manifest.entries)

    @rpc
    async def session_ended(self, appid: int) -> dict:
        """Whether ReShade ran in the session that just ended: its log in the game folder is the proof.

        One session without it is often a launcher closed early; twice in a row is worth a warning.
        """
        entry, started = self.manifest.entries.get(appid), self.sessions.pop(appid, None)
        if not entry or started is None:
            return dk_rpc.ok(managed=bool(entry))
        loaded = await asyncio.to_thread(reshade_install.loaded_since, entry, started)
        summary = await asyncio.to_thread(reshade_diag.reshade_log, entry["target_dir"])
        decky.logger.info(f"session ended: {appid} loaded={loaded} log errors={summary['errors']}")
        # AutoHDR that left the game in SDR is said once per game, not after every session
        hdr_failed = loaded and entry.get("autohdr") and summary["autohdr"] in ("off", "no_hdr") \
            and not entry.get("autohdr_warned")
        async with self.lock:
            entry["missed"] = 0 if loaded else entry.get("missed", 0) + 1
            if hdr_failed:
                entry["autohdr_warned"] = True
            try:
                await asyncio.to_thread(self.manifest.save)
            except (reshade_install.InstallError, OSError) as e:  # only a counter: the answer matters more
                decky.logger.warning(f"session ended: {appid}: not saved: {e}")
        if hdr_failed:
            decky.logger.warning(f"AutoHDR in {appid}: {summary['autohdr']}")
            return dk_rpc.ok(managed=True, loaded=True, warning=(
                f"{entry['name']} ran without HDR: turn on HDR in Steam's display settings."
                if summary["autohdr"] == "no_hdr" else
                f"AutoHDR could not switch {entry['name']} to HDR: the add-on does not work with every game. "
                "Turn AutoHDR off for it, or use a RenoDX mod if the game has one."))
        if loaded or entry["missed"] < 2:
            return dk_rpc.ok(managed=True, loaded=loaded)
        decky.logger.warning(f"ReShade did not load in {appid} twice: {entry['exe']} {entry['api']}")
        how = ("or check that its launch options still have the line DeckyReshade gives" if
               self.settings["use_launch_options"] else
               "or turn on \"Use launch options\" in Settings and paste the line it gives into the game's launch options")
        return dk_rpc.ok(managed=True, loaded=False, warning=(
            f"ReShade did not start in {entry['name']} twice in a row. Pick another executable or graphics API "
            f"for it in DeckyReshade, {how}."))

    # ---- logs ----------------------------------------------------------------------------------------------------

    @rpc
    async def get_logs(self, appid: int = 0, exe: str = "") -> dict:
        """The end of the plugin's log and, for a game, of its ReShade.log: beside ReShade when set up, else beside
        exe (the executable the panel shows)."""
        folder = ""
        entry = self.manifest.entries.get(appid)
        if entry:
            folder = entry["target_dir"]
        elif (game := self._game(appid)) and exe:
            install_dir = os.path.realpath(game["install_dir"])
            path = os.path.realpath(os.path.join(install_dir, exe))
            folder = os.path.dirname(path) if path.startswith(install_dir + os.sep) else ""
        plugin = await asyncio.to_thread(reshade_diag.tail, reshade_diag.plugin_log_path(decky), 300)
        game_log = await asyncio.to_thread(reshade_diag.tail, os.path.join(folder, reshade_install.LOG), 200)             if folder else ""
        return dk_rpc.ok(plugin=plugin, reshade=game_log)

    def _report(self):
        header = [("Plugin", VERSION), ("System", reshade_diag.os_release()), ("Settings", self.settings),
                  ("ReShade", f"{self._installed()} addon={self.release.get('addon')} "
                              f"latest={self.release.get('latest')} check_error={self.release.get('check_error', '')!r}"),
                  ("AutoHDR files", self._autohdr_ready()),
                  ("Shader packages", ", ".join(reshade_shaders.installed(self.shaders_root)) or "none"),
                  ("Library", f"{len(self.games)} games")]
        games = []
        for appid, e in self.manifest.entries.items():
            details = {"appid": appid, "folder": e["target_dir"], "exe": e["exe"], "bits": e["bits"], "api": e["api"],
                       "autohdr": e.get("autohdr", False), "renodx": e.get("renodx", ""),
                       "files": sorted(e["files"]), "wine setting": e.get("wine"),
                       "missed sessions": e.get("missed", 0), "log": reshade_diag.reshade_log(e["target_dir"])}
            games.append((e["name"], details, reshade_diag.tail(os.path.join(e["target_dir"], reshade_install.LOG), 80)))
        text = reshade_diag.report(header, games, reshade_diag.tail(reshade_diag.plugin_log_path(decky), 400))
        text = text.replace(_home().rstrip("/"), "~")  # a report is shared: no account name in its paths
        path = os.path.join(dk_update.downloads_dir(_home()), time.strftime("DeckyReshade-report-%Y%m%d-%H%M%S.txt"))
        dk_fs.write_atomic(path, text.encode("utf-8"), 0o644)
        return path

    @rpc
    async def save_report(self) -> dict:
        """A text report in the Downloads folder, for a bug report."""
        try:
            async with self.lock:  # the manifest is not read while a game is being changed
                path = await asyncio.to_thread(self._report)
        except OSError as e:
            decky.logger.exception("report failed")
            return dk_rpc.fail(f"The report could not be saved ({dk_fs.shown(e)}).")
        decky.logger.info("report saved to Downloads")
        return dk_rpc.ok(path=path)

    # ---- plugin updates ------------------------------------------------------------------------------------------

    @rpc
    async def check_for_updates(self) -> dict:
        return await asyncio.to_thread(self.updates.check, True)

    @rpc
    async def perform_update(self, expected_version: str) -> dict:
        return await asyncio.to_thread(self.updates.download, expected_version)

    async def _unload(self):
        # Synchronous on purpose (DECKY-PITFALLS §1: an await here may never return, and Decky kills the plugin
        # after ~5 s): downloads in flight are cancelled (their fetch processes killed), background tasks stop and
        # no job starts any more. A thread still copying files finishes its step; every copy is atomic.
        if not hasattr(self, "stopping"):
            return  # _main never ran
        self.stopping.set()
        if hasattr(self, "updates"):  # missing when _main failed before creating it
            self.updates.close()
        for task in list(self.tasks):
            task.cancel()
        decky.logger.info("unloaded")

    async def _uninstall(self):
        # Decky runs this on every plugin *update* too (an update is uninstall + install), so tearing games down here
        # would switch ReShade off everywhere on each update. "Turn off ReShade in all games" in the panel is the
        # cleanup before a real uninstall.
        manifest = getattr(self, "manifest", None)  # missing when _main failed before reading it
        decky.logger.info(f"uninstall/update: leaving {len(manifest.entries) if manifest else 0} game(s) set up")
