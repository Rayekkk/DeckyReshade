# Changelog

All notable changes to DeckyReshade, newest first.

## [2.0.1] - 2026-12-25

### 🔧 Changed

- **Memory:** the plugin takes about 25 MB less on Decky Loader 4.0.0.

## [2.0.0] - 2026-12-24

### ✨ Added

- **ReShade:** version 6.9.1. With **Latest**, every game set up gets it by itself; 6.8.0 can still be picked.
- **Games:** a ReShade that DeckyReshade did not put in a game's folder can be replaced with the plugin's: the game's page
  shows it with its version and a button. The file is kept and comes back when you turn ReShade off there.
- **Games:** a game whose folder or program has a name in an old character set (not UTF-8) can be turned on like any
  other.
- **Updates:** **Update channel** in About, Stable or Beta. Beta also offers test versions before their full release.

### 🔧 Changed

**Games**

- The game's page says how to open ReShade (Home) also after you turn it on, and that a new game starts with no
  effects on.
- After ReShade is turned off, the game's page keeps the graphics API and the RenoDX mod picked until the menu
  is closed. The advice to turn ReShade off and on again now also mentions AutoHDR and RenoDX, which stay off after it.
- **Turn off ReShade in all games** asks first and says what is forgotten and what stays.
- The switch of a Vulkan game says why it cannot be turned on.

**AutoHDR**

- The game's page says when to turn the AdvancedAutoHDR effect on or off by hand in a preset of your own.
- Turning it on in a game without ReShade turns ReShade on too, as the RenoDX switch does.

**HDR**

- The messages about HDR that is off also name a screen without HDR as a possible reason.

**ReShade version**

- The text of **Add-on build** says that it is for every game and what stops working without it; the first setup names
  RenoDX there too.

**Panel**

- The message of an unexpected error no longer names an internal error type.

**Plugin**

- The license is GPL-3.0-or-later with additional terms instead of BSD 3-Clause; older versions keep theirs.
- The backend is a native program instead of Python. Games set up, the downloaded ReShade, shaders and
  RenoDX mods and the settings stay as they were, and the panel keeps every function.
- Runs on x86_64 processors only, so not on ARM handhelds such as the Odin 3.

### 🐛 Fixed

**Games**

- Turning ReShade on that fails or is cut off halfway no longer leaves part of its files or its Wine setting in the game:
  everything is put back, at the latest at the next start.
- A DLL could be left empty after a power loss right after turning ReShade on.
- A switch of the ReShade version that is cut off (a full disk, a power loss) no longer leaves its DLL in a game's folder
  for good, without later updates and even after ReShade is turned off there.
- Turning ReShade off no longer deletes a DLL that was in the game folder before and is the same as the plugin's; it
  stays, and the message names it.
- Switching the ReShade version tells which games could not be updated (a full disk, an SD card that is out) instead of
  reporting success for all of them, and names the games it left alone because their ReShade file is not the plugin's.
- Turning ReShade off for a game no longer takes its files away from another entry for the same folder, such as a
  non-Steam shortcut to the same executable; the last one turned off removes them.
- Turning ReShade or a RenoDX mod off in a running Unreal Engine game no longer leaves the HDR values in its
  `Engine.ini` for good: the panel asks to close the game first.
- A game behind a link to an SD card, or alone on a drive, is no longer dropped from the list with the record of its files
  while the card or the drive is out.
- Turning ReShade off on an SD card that is taken out or turned read-only no longer leaves the plugin's files there for
  good; the message says what is left, and the next try finishes it.
- A game whose program folder was deleted can be turned off.
- A game with ReShade that is not in the library, because its SD card is out or it was removed from Steam, has its own
  page: it says so and can turn ReShade off there. Before, only turning ReShade off in all games could do that.
- An `Engine.ini` that is a link stays a link.
- Turning ReShade off in a game moved since the library was scanned takes the files out of its new folder.
- Turning ReShade off while the game's Wine prefix is on a card or drive that is out no longer leaves the plugin's settings
  in it for good: the game stays in the list until the prefix is back.
- Turning ReShade off while a RenoDX mod still downloads is no longer undone when the download ends.
- Two games that share an engine-wide RenoDX mod can be turned on at the same time; one of them could fail while both
  downloaded the mod.
- A RenoDX mod that is updated while it is being copied to another game is still recognized as the plugin's when
  ReShade is turned off there.
- Changing the add-on build while another switch runs no longer leaves the panel showing another build than games use, or
  a game with a mod that cannot load.
- A Steam game with a quote or a backslash in its name is in the list, under its correct name.
- A game that Steam's own file names only "appid_588650" (Dead Cells) is shown with its folder's name.
- Turning ReShade on no longer breaks a shader folder with a comma in its name in a game's `ReShade.ini`, or splits a
  line with an unusual character there or in `Engine.ini`.
- When the menu is opened again while a game is still being changed, its page says so and shows how the change ended. It
  stayed on the old state. Until then ReShade can only be turned off there; other games are free.
- The text of **Use the RenoDX mod** no longer says that turning the mod off resets Upgrade Path; only `Engine.ini` is
  put back.
- The text of **Use launch options** no longer says that nothing changes outside the game folder: a RenoDX mod for an
  Unreal Engine game can still change its `Engine.ini`.

**ReShade version**

- With **Latest**, a new ReShade that comes with a plugin update reaches the games when Decky starts next. It could wait
  a day or longer, until the next check of reshade.me.
- A switch of the build or version that a crash or power loss cut off is finished at the next start; if the plugin is
  stopped normally while ReShade still downloads, the switch is undone. The panel showed the new choice
  while games kept the old ReShade. The add-on build has to be picked again: some online games do not allow it.

**Panel**

- A switch whose change failed goes back to where it was; it used to stay where it was pressed until the panel was opened
  again.
- Cancelling **Remove downloaded files** no longer leaves the **Troubleshooting** page.
- Answering the question of **Use Rayek's store** no longer closes About, and an error of the change is shown there.
- After a choice from a list, the focus is on that list again.

**Settings**

- Values the installed version does not know are kept in the settings file when a setting is changed.

**Plugin**

- Messages no longer point to a "Settings" page the panel does not have; they name the **ReShade version** page.
- The message that the list of games is damaged is no longer cleared by the automatic check for a new ReShade.
- A Steam client without the game start and end event no longer stops the plugin from loading.
- The Shaders page says why the package list could not be loaded and offers **Try again**, instead of showing a spinner
  forever.
- A required shader package that is missing after an interrupted setup can be installed from the Shaders page.
- A shader package whose install was cut off is completed at the next start, instead of being shown as installed with
  files missing.
- The saved report hides the name of your account in the paths of ReShade's log too, and the plugin's own log no longer
  has it in paths.
- One unusual entry in Steam's list of non-Steam games no longer hides the whole library.
- An unusual section in the RenoDX wiki no longer stops the list from updating, and a damaged saved list no longer stops
  the plugin from starting.
- Downloads and temp files left by an interrupted install are removed when the plugin starts, and a full disk no longer
  stops it from starting.

## [1.1.0] - 2026-12-08

### ✨ Added

- **Updates:** a new version is found by itself (when Decky starts, then once a day) and shown in a green banner at
  the top of the plugin.
- **Updates:** Decky's own update badge and **Update** button appear for the plugin, whichever store is selected.

### 🔧 Changed

- **Updates:** **Update to &lt;version&gt;** downloads the release and opens Decky's install window; no more installing
  the ZIP by hand.
- **Speed:** opening the plugin no longer pauses it while games are matched with RenoDX mods, and coming back from
  a menu or a dialog no longer scans the library again.
- **Speed:** a game page reads much less of a game's files to find its graphics API (Unity games, SD cards).
- **Logs:** a refused change (for example "close the game first") is logged as a warning, not as an error with a
  traceback.

### 🐛 Fixed

**Games**
- A change that failed half way (for example AutoHDR while offline) no longer records the new choice; trying
  again could leave AutoHDR and a RenoDX mod on together.
- An Unreal Engine game moved to another library gets its Engine.ini back when ReShade is turned off, instead of
  keeping it read-only.
- **Another RenoDX mod** shows the newest list after the RenoDX list is refreshed.

**Panel**
- **Dismiss** hides a failed download's message at once.

**Plugin**
- Stopping or updating the plugin no longer leaves it busy at full CPU until Decky kills it after 5 s.

## [1.0.0] - 2026-11-03

### ✨ Added

**Plugin**
- Initial release, tested on Lenovo Legion Go 2 with SteamOS 3.9.5.

**Setup**
- A guided first setup: ReShade build (add-on build by default), version and AutoHDR, then one download.

**Games**
- Set up per game from the Quick Access Menu, starting with the game that is running: ReShade on or off.
- The executable and graphics API are read from the game itself (32/64-bit, DirectX 8-12, OpenGL,
  dinput8 as a fallback) and can all be changed.
- A game moved to another library is followed there, and one that was uninstalled leaves the list by
  itself; a game on an SD card that is out stays set up.
- A game that ships a shader compiler too old for DirectX 12 effects (Windows 8.1's) gets a newer one;
  the game's own is kept beside it and put back when ReShade is turned off.

**Non-Steam games**
- Windows shortcuts and emulators work like Steam games.

**AutoHDR**
- Per game, the AutoHDR add-on (switched on for the game) and Pumbo's AdvancedAutoHDR, with a first
  preset; a start that stayed in SDR is shown on the game's page and said once.
- The HDR part of a game's page says when HDR is off in Steam, with a button to the setting.

**RenoDX**
- Per game, the mod list from the RenoDX wiki with each mod's status and note, matched to the library;
  a mod is installed only from a known author's GitHub release that matches GitHub's checksum.
- The engine-wide Unreal Engine and Unity mods for the games their own lists name; ones that need steps
  the plugin cannot take (a build from Discord, DLSS) are links.
- An Unreal Engine game whose list asks for Engine.ini gets its HDR lines (read-only) and Upgrade Path
  Off; turning the mod off puts its Engine.ini back.

**ReShade**
- The newest version DeckyReshade has checksums for, with automatic updates, or a fixed known version
  (6.3.3 to 6.8.0); a newer ReShade on reshade.me is announced and comes with a plugin update.

**Launch options**
- None needed: ReShade starts by itself, and OpenGL games (and Direct3D 10 when picked by hand) get a
  Wine setting for their executable, removed again with ReShade.
- **Use launch options** in Settings leaves Wine alone instead: turning a game on copies its launch options
  line, and the game's page has a Copy button.

**Shaders**
- Packages from ReShade's own list, shared by all games, with updates.

**Logs**
- When ReShade last started in a game and its errors, ReShade's and the plugin's log in the panel, and a
  report saved to Downloads.
- A warning when ReShade did not start in a game twice in a row.

**Downloads**
- Downloaded files can be removed from the panel.

**About**
- **Use Rayek's store** makes Rayek's store Decky's store channel after you confirm, so Decky's Store tab
  lists Rayek's plugins and offers their updates.
