# DeckyReshade guide

Everything that does not fit in the [README](../README.md). New here? Start with [Installation](../README.md#installation) and [Quick start](../README.md#quick-start).

**Use it:** [Every page](#using-deckyreshade) · [Troubleshooting](#troubleshooting) · [Updates](#updates)<br>
**Go deeper:** [What was tested](#what-was-tested) · [How it works](#how-it-works) · [Development](#development) · [Credits](#credits)

## Using DeckyReshade

ReShade itself works under Proton, but setting it up by hand means finding the right executable, the right DLL
name and bitness, a shader compiler Proton lacks, shader folders and launch options, and doing it again for every
update. DeckyReshade does all of that from the Quick Access Menu and keeps track of it, so it can also be undone.

| Feature | What you get |
|---|---|
| **Guided setup** | On first open it asks which ReShade build (add-ons, recommended) and version you want and whether to get AutoHDR, then downloads everything (about 15 MB) |
| **Per game** | The game you are playing is at the top. The executable, its bitness and its graphics API are read from the game files; you can change both |
| **Non-Steam games** | Windows games and emulators added to Steam work like Steam games |
| **AutoHDR** | HDR for SDR games on HDR screens (Steam Deck OLED, Legion Go 2 and other OLED handhelds), per game |
| **RenoDX** | Every game in your library that has a [RenoDX](https://github.com/clshortfuse/renodx) HDR mod shows its status and notes, including the Unreal Engine and Unity mods for the games they list; one switch downloads and installs it, with the Engine.ini lines an Unreal Engine game's note asks for |
| **ReShade updates** | The newest ReShade DeckyReshade has checksums for, updated automatically in every game, or a fixed version (6.3.3 to 6.9.1); a newer ReShade on reshade.me is announced and comes with a plugin update |
| **Shader packages** | The same list ReShade's own installer offers, shared by all games, with updates |
| **No launch options** | ReShade starts by itself; OpenGL games (and Direct3D 10 when picked by hand) get a Wine setting for their executable alone, removed again with ReShade. Prefer launch options? **Use launch options** gives every game a Copy button |
| **Never fails silently** | Each game shows when ReShade last started and its errors, and whether AutoHDR got HDR; if ReShade did not start twice in a row, you are told what to change |
| **Logs and report** | ReShade's log per game, the plugin's log, and a one-file report for bug reports |
| **Clean rollback** | Only files the plugin wrote are removed (checked by SHA-256), and a game file or setting it changed (a shader compiler set aside, a Wine setting, an Engine.ini) is put back; your ReShade settings and presets stay (only an AutoHDR starter preset you never changed goes with AutoHDR) |
| **Updates** | A newer release shows a green banner and Decky's update badge; **Update to &lt;version&gt;** downloads it from GitHub, checks it and opens Decky's install window |

### What works and what does not

| Requirement | Details |
|---|---|
| System | SteamOS in Gaming Mode on an x86_64 processor (not ARM), with the newest stable [Decky Loader](https://decky.xyz) |
| Games | Windows games run through Proton that use DirectX 8, 9, 10, 11, 12 or OpenGL |
| AutoHDR | The add-on build, a DirectX 10/11/12 game, an HDR screen and HDR turned on in Steam's display settings |
| RenoDX | The add-on build and a mod in the RenoDX list with a direct download for the game's bitness |
| Network | For setup, ReShade updates, shader packages and RenoDX mods; GitHub for plugin updates (when Decky starts, then once a day) |

Native Vulkan games (and the Vulkan modes of games such as Hades or Red Dead Redemption 2) are not supported:
ReShade hooks Vulkan as a Windows Vulkan layer, which Proton does not load. DirectX games are fine even though
Proton runs them on Vulkan, because ReShade sits in front of DirectX. Games that Steam runs as native Linux
versions have no Windows executable; force a Proton version in the game's compatibility settings first.

ReShade's **add-on build** switches its add-ons off in online multiplayer games, and putting DLLs in a game's
folder can get you kicked or banned where anti-cheat is used: games with anti-cheat files (Easy Anti-Cheat,
BattlEye, XIGNCODE, nProtect GameGuard, PunkBuster, EQU8) get a red warning on their page.

### Setup

<a href="screenshots/setup.png"><img src="screenshots/setup.png" alt="Setup: choosing the ReShade build" width="360"></a>

The first time you open the plugin, it asks for the ReShade build (add-ons recommended), the version (latest)
and AutoHDR. **Download and set up** then gets everything.

### Main page

<a href="screenshots/overview.png"><img src="screenshots/overview.png" alt="The plugin's main page: Games, Shaders, ReShade version, Troubleshooting, About" width="360"></a>

The main page lists what you can do; each row opens its own page and **‹** takes you back.

### Games

<a href="screenshots/games.png"><img src="screenshots/games.png" alt="The game list with each game's RenoDX status" width="360"></a>
<a href="screenshots/game.png"><img src="screenshots/game.png" alt="A game's page: ReShade and HDR, with a RenoDX mod and its note" width="360"></a>

**Games** lists your library: the games with ReShade first, then all others, the one you are playing on top, each
with its RenoDX status. A game's page has three parts:

| Part | What is in it |
|---|---|
| **ReShade** | The switch, when ReShade last started in the game with its errors, and how to open it: the Home key, which you can map to a back button in the game's controller layout. A new game starts with no effects on; you pick them in ReShade. **Replace with ReShade …** when the folder has a ReShade DeckyReshade did not put there |
| **HDR** | **Open display settings** when HDR is off in Steam; **AutoHDR** and what its last start did; the game's **RenoDX mod** with its status, maintainer and the list's note in a frame (green working, yellow in progress, red anything else), **Use the RenoDX mod**, **Update RenoDX mod**, and **Another RenoDX mod** when the match is wrong or missing |
| **Advanced** | **Executable** (the one running right now is marked), **Graphics API** (Auto, or DirectX 10/11/12, Direct3D 8/9, 10, 11, 12, OpenGL, or dinput8 as a last resort) and **Show ReShade log** |

Changing anything while ReShade is on sets the game up again with the new choice. After you turn ReShade off, the page
keeps the graphics API and the RenoDX mod you had until you close the menu, so you can turn it on again the same way;
AutoHDR and the mod itself stay off until you turn them on. Turning on AutoHDR or a mod turns ReShade on too.

### HDR: AutoHDR and RenoDX

- **AutoHDR** adds the [AutoHDR add-on](https://github.com/EndlesslyFlowering/AutoHDR-ReShade), switches it on in
  `ReShade.ini` (`[HDR] EnableHDR=1`) and turns on [Pumbo's AdvancedAutoHDR](https://github.com/Filoppi/PumboAutoHDR)
  in a first preset (only when the game has no preset yet; in one of your own, turn the effect on yourself, and off
  again for a RenoDX mod). Fine-tune it in ReShade's menu. The add-on does not work
  with every game (Cult of the Lamb stays in SDR): after a start that stayed in SDR, the game's page and a message say
  so.
- **RenoDX** mods rebuild a game's tone mapping for real HDR. The list comes from the [RenoDX
  wiki](https://github.com/clshortfuse/renodx/wiki/Mods) and is refreshed when Decky starts, at most once a day. A mod
  is installed only from the GitHub release of a RenoDX author DeckyReshade knows, and only when it matches the
  checksum GitHub publishes for it; mods only on Nexus Mods or Discord, or from another author, show their link to
  install by hand. The engine-wide mods for Unreal Engine (the Extended one first) and Unity are offered only for the
  games their own tables list, with the table's note (often a setting for the RenoDX menu). A game's own mod comes
  first when it can be installed from here. For an Unreal Engine Extended game whose note is "Engine.ini",
  DeckyReshade also adds the HDR lines the wiki gives to the game's `Engine.ini` in its prefix (or only the ones its
  note names), makes the file read-only as the wiki asks and sets the mod's Upgrade Path to Off; turning the mod off
  puts the file back as it was (the game must have been started once, so its settings folder exists). A note saying
  "Upgrade Path: Off" gets that setting too. One that is not marked working, or whose note asks for a build from
  Discord or DLSS changes, is a link to install by hand. The Source Engine mod needs a DXVK proxy and is not offered.
- Both need HDR turned on in Steam's display settings (Steam then gives games HDR output); the HDR part of a game's
  page says when it is off, with a button to the setting. A RenoDX mod for a game with its own HDR setting also
  needs that setting on in the game. Use one or the other: together they tone-map twice, so each switch is off while
  the other is on.

### Shaders

<a href="screenshots/shaders.png"><img src="screenshots/shaders.png" alt="Installed shader packages and the package list" width="360"></a>

The standard effects and SweetFX come with setup. Any package from ReShade's own list can be added or removed;
**Update shaders** fetches their newest versions. All games share them.

### ReShade version

<a href="screenshots/reshade-version.png"><img src="screenshots/reshade-version.png" alt="ReShade version, build and launch options setting" width="360"></a>

- **Version**: *Latest* is the newest version DeckyReshade has checksums for, and every game gets new versions by
  itself: one that comes with a DeckyReshade update is installed when Decky starts next. reshade.me is checked when Decky
  starts, once a day (at every start while a known newer version could not be downloaded), and a newer ReShade there is
  announced until a DeckyReshade update brings it. A fixed version stays until you change it (6.5.1 is the one to try when
  a DXVK HDR game breaks ReShade's menu).
- **Add-on build**: needed for AutoHDR, RenoDX and depth add-ons. The switch is for every game: while it is off, they do
  not work in any. A game you change meanwhile loses its AutoHDR or RenoDX choice; the others get HDR back with the build.
- **Use launch options** (off by default): see below.
- **RenoDX mod list**: refresh it by hand.

### Launch options

DeckyReshade never touches launch options, so it works the same next to your own options and other tools such as
[Decky Launch Options](https://github.com/Rayekkk/DeckyLaunchOptions). Proton already loads `dxgi`, `d3d9`, `d3d11`
and `d3d12` from the game folder first (DirectX 9 to 12 games), and Wine does the same for `d3dcompiler_47` and
`dinput8`. OpenGL games, and Direct3D 10 when you pick it by hand, get a Wine setting in their prefix instead, for
their executable alone; it is made the first time you turn ReShade on and taken out when you turn it off. That needs the game to have been started once (Proton makes its prefix then)
and to be closed at the time.

If ReShade does not start in a game this way (for example with `PROTON_USE_WINED3D=1` or your own `dxgi=b`), turn
on **Use launch options**: games you turn on then get no Wine setting (outside the game folder only an `Engine.ini` is
changed, for an Unreal Engine game whose RenoDX mod asks for it), and you add a line such as
`WINEDLLOVERRIDES="d3dcompiler_47=n,b;dxgi=n,b" %command%` to the game's launch options. Turning a game on copies
its line, and **Copy launch options** on the game's page copies it again.

### About

**About** shows the version and checks for [updates](#updates).

**Use Rayek's store** sets Decky's store channel to Rayek's store (`https://decky.rayek.workers.dev`)
after you confirm, so Decky's **Store** tab lists Rayek's plugins and offers their updates. Plugins from
the official store stay installed, but get no update offers while it is selected; switch back in
**Decky Settings → General → Store channel → Default**.

## Troubleshooting

<a href="screenshots/troubleshooting.png"><img src="screenshots/troubleshooting.png" alt="Troubleshooting: logs, report and removing downloaded files" width="360"></a>

| What you see | What to do |
|---|---|
| "ReShade has not started in this game yet" after playing | Pick the **Executable** marked *running now* while the game runs, or another **Graphics API**; dinput8 works with most games |
| "ReShade did not start in … twice in a row" | The same, or turn on **Use launch options** and paste the line into the game's launch options |
| "Start the game once first…" | An OpenGL or Direct3D 10 game needs its Proton prefix, and an Unreal Engine game set up with Engine.ini its settings folder: start the game, quit it, then try again |
| "…close the game first…" | Wine (or the game, for Engine.ini) writes its settings back when the game exits; quit the game and try again |
| "This game's Unreal Engine folders are not where DeckyReshade looks for them" | Add the Engine.ini lines from the RenoDX list by hand |
| "…already has its own Wine setting for…" | Your own Wine setting for that DLL stays; turn on **Use launch options** instead |
| Errors under "Last start" | **Show ReShade log** names the failing effect; **Update shaders**, or turn that effect off in ReShade |
| Every effect fails with "unrecognized compiler target 'vs_5_1'" | The game's own shader compiler is too old for DirectX 12: turn ReShade off and on again for the game, and DeckyReshade puts a newer one in (the game's is kept). Then turn AutoHDR or the RenoDX mod on again if the game used one |
| "No Windows executable found" | Steam runs the native Linux version; force Proton in the game's compatibility settings |
| "…is a ReShade that DeckyReshade did not put there" | Press **Replace with ReShade …** on the game's page; the old file is kept and comes back when you turn ReShade off there |
| "This game uses Vulkan, which is not supported" | If the game has a DirectX mode, switch the game to it and pick it under **Graphics API** |
| "…already exists in the game folder and is not ours" | A mod uses the same file name; the plugin leaves it alone |
| "…set aside earlier in the game folder, is another file…" | Two different files of yours have been in ReShade's place: in Desktop Mode, move or delete the one you do not need (`dxgi.dll` or `dxgi.dll.deckyreshade-backup`), then try again |
| "Not updated to ReShade …, because their ReShade file is not the plugin's" | The DLL was there before you turned ReShade on, or something replaced it since; the game's page says what it is and what to do |
| "Not in the library now" on a game's page | Its SD card or drive is out, or the game was removed from Steam and its folder stayed. Put the card or drive back, or press **Turn off ReShade** there; that needs the game's folder |
| "The game's settings folder is not available" | It is on a card or drive that is out; put it back and turn the RenoDX mod on again |
| "The game's folder is not available" | Its SD card or drive is out; put it back and try again. If you deleted the game, make its empty folder again and turn ReShade off |
| "The game's Wine prefix is not available", "Engine.ini: its link leads nowhere" | They are on a card or drive that is out; put it back and try again. If what the link leads to is gone for good, delete the dead link in Desktop Mode and turn ReShade off once more |
| "ReShade is not fully turned off (…)" | The system did not let the named files be changed, for example on an SD card that turned read-only; when they can be changed again, turn ReShade off once more, or restart Decky |
| Washed-out or too bright HDR | Turn on HDR in Steam's display settings, and use AutoHDR or RenoDX, not both |
| "… ran without HDR" | Turn on HDR in Steam's display settings; a screen without HDR cannot show AutoHDR or RenoDX |
| "AutoHDR could not switch … to HDR" | The AutoHDR add-on does not work with this game; turn AutoHDR off for it, or use a RenoDX mod if there is one |
| "Could not check for a new ReShade" | reshade.me is unreachable; games keep their ReShade, it checks again at the first start of Decky a day later, or at once with **Check for a new ReShade now** |

**Reporting a problem:** **Troubleshooting → Save report to Downloads** saves the plugin log, settings and every
game's ReShade log to one file; attach it with the game and what the page says.
[CHANGELOG.md](../CHANGELOG.md) lists the changes in each version.

## Updates

Open **About → Check for updates**. When a newer release is out, **Update to &lt;version&gt;** checks its ZIP against the SHA-256 GitHub publishes,
saves it to your Downloads folder and opens Decky's install window; confirm it to update. If you closed the window,
**Install &lt;version&gt;** opens it again. Your games stay
set up.

**Update channel** says which versions are offered: **Stable**, the default, only full releases; **Beta** also test
versions such as `2.1.0-pre.1` before their full release. Back on **Stable** you keep the installed version until a
newer full release is out.

**Check automatically**, on by default, looks for a new version when Decky starts and then once a day; turn it off to
check only with the button. **Hide update banner** removes the green banner from the main page; updates still show in
**About** and in Decky's plugin list.

### Uninstalling

Open **Games**, press **Turn off ReShade in all games** and confirm first: Decky handles a plugin update as uninstall plus
install, so the plugin never removes anything from games on its own. Then **Troubleshooting → Remove downloaded
files** deletes ReShade, add-ons and shaders. To clean a game by hand:

- delete the ReShade DLL (`dxgi.dll`, `d3d9.dll`, … next to its executable), `d3dcompiler_47.dll` if the game did
  not ship one, `AutoHDR.addon*` and `renodx-*.addon*`; then rename any file ending in `.deckyreshade-backup` there
  back to its name;
- an OpenGL or Direct3D 10 game also has a `DllOverrides` key for its executable under `Software\Wine\AppDefaults`
  in its prefix's `user.reg`;
- an Unreal Engine game set up with Engine.ini has `Engine.ini.deckyreshade-backup` beside its `Engine.ini`
  (`AppData/Local/<project>/Saved/Config/Windows` in its prefix): rename it back;
- launch options you added yourself stay until you remove them.

## What was tested

Consoles: Legion Go 2 (HDR) on SteamOS 3.9.5 with Decky Loader 3.3.1, and Legion Go S. I tested DeckyReshade in
Gaming Mode:

- setup, switching ReShade versions, the logs and the report;
- ReShade in DirectX 11, DirectX 12 and OpenGL games without launch options, with the shaders compiling;
- RenoDX mods, including the engine-wide Unity and Unreal Engine ones (with Engine.ini), and the HDR picture
  they give in games;
- AutoHDR switching a DirectX 11 game to HDR, according to the logs. I have not judged its picture by eye yet;
- executable and API detection across a 47-game library.

Version 2.0.0 was also checked on Legion Go 2 with SteamOS 3.9.10 and Decky Loader 4.0.0, mostly by the logs, the files
and the panel's texts:

- I turned on an effect in ReShade's menu in Hollow Knight, and the picture changed at once;
- ReShade 6.8.0 in a DirectX 11 game with AutoHDR (Hollow Knight), a DirectX 9 game (This War of Mine) and a 32-bit OpenGL
  game (The Binding of Isaac: Rebirth): the shaders compile, and turning ReShade off puts the game's files and Wine settings
  back;
- turning ReShade off is refused while an Unreal Engine game set up with Engine.ini runs (Satisfactory), and nothing changes;
- a missing Standard effects package installed again from the Shaders page;
- the update from ReShade 6.8.0 to 6.9.1 when the plugin starts, and Hollow Knight started with 6.9.1, with AutoHDR in HDR.
  **Simulated:** the choice of the latest version and the time of the last check were written into the plugin's files by
  hand, and Hollow Knight was the only game set up.

Not tested yet: DirectX 8 and 10 games, non-Steam games, the Steam Deck and other handhelds.

Every DLL and add-on placed in a game folder is checked by SHA-256, and turning ReShade off restores each game's
files and Wine settings. Automated tests run on Linux for every change.

DeckyReshade changes files in your game folders. It is provided as is, without warranty (see
[LICENSE](../LICENSE)); use it at your own risk.

## How it works

ReShade is not on GitHub. Its homepage links the current installer, and that link is the version check. The
installer is a ZIP archive behind a Windows program, so the plugin reads `ReShade32.dll` and `ReShade64.dll`
straight out of it and checks their PE headers. reshade.me publishes no checksums, so only versions whose installers'
SHA-256 the plugin carries are installed; a failed check changes nothing already set up. RenoDX snapshot builds
change daily, so each one is checked against the SHA-256 GitHub reports for its author's release asset, and only the
accounts of known RenoDX authors are used: the wiki that lists the mods can be edited by anyone. Proton's own
`d3dcompiler_47` cannot compile ReShade's effects, so Microsoft's comes from Mozilla's fxc2 repository at a fixed
commit, checked by SHA-256, and so does the AutoHDR add-on from its release.

The executable is the one the game is running, else the best guess (Unreal's `-Shipping` build, the game's name,
size; launchers, crash handlers and Vulkan builds rank lower; a non-Steam shortcut names its own). Its PE header
gives the bitness. The graphics API comes from what it imports: only DirectX 10-12 decides alone, because engines
link OpenGL as a fallback (Unity) and big DirectX 12 games import Direct3D 9 for side jobs, so the DLL names the
files mention are read too, and the engine DLLs beside an exe that says nothing (Hades).

Next to the executable go ReShade under the API's name, `d3dcompiler_47.dll` for the same bitness, the add-ons in
use and a `ReShade.ini` pointing at the shared shader folders. A game that ships its own `d3dcompiler_47.dll` keeps it
when it can build Shader Model 5.1; an older one (Windows 8.1's, which fails every DirectX 12 effect) is set aside as
`d3dcompiler_47.dll.deckyreshade-backup` and put back when you turn ReShade off. Files are only
ever added: a file of the same name that is not ours stops the setup (another ReShade can be set aside the same way with
the button on the game's page), every file is recorded with its
SHA-256 before it is written and removed only while it still matches; one that was there before with the same content is
used and stays. Turning ReShade on either finishes or is undone, at the next start when it was interrupted. `ReShade.ini`, your presets and `ReShade.log` stay as your
settings; the first AutoHDR preset the plugin writes goes with AutoHDR while you have not changed it.
A ReShade update replaces only the files that still match what was installed, and names the games whose ReShade file does
not.

For OpenGL and Direct3D 10 the plugin adds `"<api>"="native,builtin"` under
`Software\Wine\AppDefaults\<exe>\DllOverrides` in the prefix's `user.reg`, only while no process runs in
that prefix, and removes it only while it still has that value; a value you set yourself is never changed.

For an Unreal Engine game whose RenoDX note asks for Engine.ini, the plugin finds the project (the folder with
`Binaries` and `Content`), adds the wiki's values to `Engine.ini` under `AppData/Local/<project>/Saved/Config` in the
prefix (keeping the rest of the file), makes it read-only and keeps the original beside it, and sets the mod's
Upgrade Path to Off in `ReShade.ini` (`[renodx] Set_Path=0`). Turning the mod off puts the original back while the
file is still what the plugin wrote. A RenoDX add-on that is already the newest snapshot (the same SHA-256 as on
GitHub) is not downloaded again, so an engine-wide mod is fetched once for all its games.

A game moved to another library (Steam takes ReShade's files along) is followed there when the library is
scanned, and one that is no longer installed is dropped from the list; a game on an SD card or drive that is out stays
set up until it is back. An empty folder outside your home folder, on no mounted drive, counts as the place of a drive
that is out.

After each session the plugin checks that ReShade wrote its log during it; a game where it did not twice in a
row gets a notification, and so, once, does a game where the AutoHDR add-on left the picture in SDR. Nothing is installed system-wide and Proton is not modified.

## Development

Requires Node.js 24, Rust through rustup (the toolchain and the musl target are pinned in
`backend/rust-toolchain.toml`) and Python 3.14. The backend tests for Linux run in WSL on Windows.

```bash
npm ci --ignore-scripts --no-audit --no-fund
npm run check          # everything below in one go
npm run typecheck      # frontend types
npm run test:copies    # the files copied from DeckyKit-RS are its own
npm run test:backend   # the panel calls only methods the backend has
npm run test:rust      # backend: format, clippy, tests (Windows and Linux), cargo deny
npm run test:frontend  # panel tests (navigation, game page switches)
npm run build          # the frontend and the backend (bin/backend-x86_64)
npm run package        # create artifacts/DeckyReshade-<version>.zip and its .sha256
```

The code shared with my other Decky plugins comes from [DeckyKit-RS](https://github.com/Rayekkk/DeckyKit-RS) at one
tag, named in `package.json`, `backend/Cargo.toml` and `.github/workflows/`. `main.py`, `rollup.config.js` and a few
files in `backend/` and `tests/` are its copies.

A release: commit, run `npm run check`, then tag the commit with the version and push the tag. CI makes a draft release
with the ZIP and its `.sha256`; I publish it after testing that ZIP on a device.

Install the result through Decky's **Install Plugin from ZIP**. GitHub Actions runs the backend tests on Linux and
checks the frontend and the built ZIP, which must not contain any DLL, EXE or add-on. Steam, Decky and
the download servers are mocked in the tests; game sessions still need testing on a handheld. `tests/diff/` compares
the backend with the Python one of 1.1.0.

## Credits

- **crosire** and [ReShade](https://reshade.me) - the post-processing injector
- **EndlesslyFlowering** - the [AutoHDR add-on](https://github.com/EndlesslyFlowering/AutoHDR-ReShade)
- **Pumbo (Filoppi)** - [AdvancedAutoHDR](https://github.com/Filoppi/PumboAutoHDR)
- **clshortfuse** and the [RenoDX](https://github.com/clshortfuse/renodx) mod authors
- [Mozilla fxc2](https://github.com/mozilla/fxc2) - Microsoft's shader compiler for Proton
- The shader authors in ReShade's package list
- [LetMeReShade](https://github.com/Cliffback/LetMeReShade) - the Decky plugin that showed ReShade belongs in Gaming Mode
- [Decky Loader](https://github.com/SteamDeckHomebrew/decky-loader) - the plugin platform

Component licenses are recorded in [NOTICE](../NOTICE).

ReShade, the add-ons, RenoDX mods, shaders and Microsoft's compiler are not included; each is downloaded on your
device from its authors and stays under its own license.
