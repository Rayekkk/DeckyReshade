<p><img src="docs/banner.png" alt="DeckyReshade: ReShade, AutoHDR and RenoDX on SteamOS" width="100%"></p>

<div align="center">

[![Release](https://img.shields.io/github/v/release/Rayekkk/DeckyReshade?label=release&style=flat-square&logoColor=white&logo=github&color=C2410C)](https://github.com/Rayekkk/DeckyReshade/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/Rayekkk/DeckyReshade/total?label=downloads&style=flat-square&logoColor=white&color=15803D&logo=data%3Aimage%2Fsvg%2Bxml%3Bbase64%2CPHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAyNCAyNCIgZmlsbD0iI2ZmZiI%2BPHBhdGggZD0iTTkgMmg2djhoNWwtOCA4LTgtOGg1ek0zIDIwaDE4djJIM3oiLz48L3N2Zz4%3D)](https://github.com/Rayekkk/DeckyReshade/releases)
[![Last commit](https://img.shields.io/github/last-commit/Rayekkk/DeckyReshade?label=last%20commit&style=flat-square&logoColor=white&logo=git&color=0969DA)](https://github.com/Rayekkk/DeckyReshade/commits/main)
[![License](https://img.shields.io/github/license/Rayekkk/DeckyReshade?label=license&style=flat-square&logoColor=white&logo=opensourceinitiative&color=9A6700)](LICENSE)<br>
[![Tested on](https://img.shields.io/badge/tested_on-Legion_Go_2_%7C_Legion_Go_S-6E40C9?style=flat-square&logoColor=white&logo=lenovo)](#requirements)
[![SteamOS 3.9.5 or newer](https://img.shields.io/badge/SteamOS-3.9.5%2B-0E7490?style=flat-square&logoColor=white&logo=steam)](#requirements)

**ReShade for Windows games on SteamOS, set up from Gaming Mode.** Turn on ReShade, AutoHDR or a RenoDX HDR mod per game. DeckyReshade finds the right files, downloads everything from its authors and can undo every change. No launch options needed.

[Features](#features) · [Requirements](#requirements) · [Compatibility](#compatibility) · [Installation](#installation) · [Quick start](#quick-start) · [Common problems](#common-problems) · [Documentation](#documentation)

</div>

<table>
<tr>
<td align="center" width="33%"><a href="docs/screenshots/game.png"><img src="docs/screenshots/game.png" alt="Page of Hollow Knight with ReShade on and a RenoDX mod"></a><br><a href="docs/GUIDE.md#games">A game</a></td>
<td align="center" width="33%"><a href="docs/screenshots/games.png"><img src="docs/screenshots/games.png" alt="List of games with ReShade and RenoDX status"></a><br><a href="docs/GUIDE.md#games">Games</a></td>
<td align="center" width="33%"><a href="docs/screenshots/shaders.png"><img src="docs/screenshots/shaders.png" alt="Installed shader packages and the package list"></a><br><a href="docs/GUIDE.md#shaders">Shaders</a></td>
</tr>
<tr>
<td align="center" width="33%"><a href="docs/screenshots/reshade-version.png"><img src="docs/screenshots/reshade-version.png" alt="ReShade version, add-on build and launch options"></a><br><a href="docs/GUIDE.md#reshade-version">ReShade version</a></td>
<td align="center" width="33%"><a href="docs/screenshots/overview.png"><img src="docs/screenshots/overview.png" alt="Main page with Games, Shaders, ReShade version, Troubleshooting and About"></a><br><a href="docs/GUIDE.md#main-page">Main page</a></td>
<td align="center" width="33%"><a href="docs/screenshots/troubleshooting.png"><img src="docs/screenshots/troubleshooting.png" alt="Troubleshooting page with logs and the report"></a><br><a href="docs/GUIDE.md#troubleshooting">Troubleshooting</a></td>
</tr>
</table>

## Features

| Feature | What you can do |
|---|---|
| **[ReShade per game](docs/GUIDE.md#games)** | Turn ReShade on with one switch. The executable and graphics API are read from the game, and you can change both |
| **[RenoDX](docs/GUIDE.md#hdr-autohdr-and-renodx)** | See which of your games have a RenoDX HDR mod, with its status and notes, and install it with one switch |
| **[AutoHDR](docs/GUIDE.md#hdr-autohdr-and-renodx)** | Get HDR in SDR games on an HDR screen |
| **[Shader packages](docs/GUIDE.md#shaders)** | Add packages from the same list as ReShade's own installer. All games share them |
| **[ReShade updates](docs/GUIDE.md#reshade-version)** | Let new ReShade versions reach every game by themselves, or keep a fixed version |
| **[Launch options](docs/GUIDE.md#launch-options)** | None needed. If a game still needs them, **Use launch options** gives each game a line to copy |
| **[Status and logs](docs/GUIDE.md#troubleshooting)** | See when ReShade last started in each game and what failed, and save a report |
| **[Clean removal](docs/GUIDE.md#uninstalling)** | Turn ReShade off and get the game's files back as they were |

Everything is set up from the Quick Access Menu. ReShade, shaders and mods are downloaded on your device from their
authors.

**Safety:** every DLL and add-on placed in a game folder is checked by SHA-256, and a file of the same name that is not
the plugin's stops the setup; another ReShade can be replaced with a button. Turning ReShade off puts back the files set
aside and the Wine settings. The plugin never removes anything from games on its own, so turn ReShade off in all games
before you uninstall it.

> [!WARNING]
> Files added to a game's folder can get you banned in games with anti-cheat. DeckyReshade shows a red warning on their pages.

## Requirements

| Requirement | Details |
|---|---|
| **Device** | A SteamOS handheld with an x86_64 processor (not ARM ones such as the Odin 3). Tested on the **Legion Go 2** and **Legion Go S** |
| **System** | SteamOS in Gaming Mode, tested on 3.9.5 and 3.9.10 |
| **Plugin loader** | The newest stable [Decky Loader](https://decky.xyz) |
| **Games** | Windows games run through Proton. Native Linux and [Vulkan games](docs/GUIDE.md#what-works-and-what-does-not) do not work |
| **HDR** | For AutoHDR and RenoDX: an HDR screen, with HDR turned on in Steam's display settings |

Version 2.0.0 has been tested only on the Legion Go 2 so far; the Legion Go S was tested with an earlier version.

Not checked yet: DirectX 8 and 10 games, non-Steam games, and how AutoHDR looks (I only confirmed in the logs that it turns HDR on).

## Compatibility

| Feature | DirectX 12 | DirectX 11 | DirectX 10 | DirectX 9 | DirectX 8 | OpenGL | Vulkan |
|---|:---:|:---:|:---:|:---:|:---:|:---:|:---:|
| ReShade | ✅ | ✅ | ⚠️ ¹ | ✅ ⁴ | ⚠️ | ✅ ¹ | ❌ ² |
| AutoHDR | ⚠️ | ✅ ³ | ⚠️ | ❌ | ❌ | ❌ | ❌ |

✅ supported · ⚠️ beta, not tested there · ➖ not needed there · ❌ not supported yet

¹ OpenGL games, and DirectX 10 games only when you pick Direct3D 10 by hand, get a Wine setting in the game's prefix instead of launch options; start the game once first.
² Native Vulkan games and Vulkan modes. DirectX games work, even though Proton runs them on Vulkan.
³ Confirmed in the logs that it turns HDR on; the picture has not been judged by eye yet.
⁴ Confirmed in the logs of one game: ReShade starts and its shaders compile.
RenoDX is not in the table: it depends on the mod, not the API, so any game with a mod in the RenoDX list can use it.

Every condition, model and check: [Compatibility in the guide](docs/GUIDE.md#what-works-and-what-does-not).

## Installation

### From Rayek's store (recommended)

1. In Gaming Mode, open **Quick Access Menu → Decky → Settings → General**.
2. Set **Store channel** to **Custom** and paste this address:

   ```
   https://decky.rayek.workers.dev
   ```

3. Open Decky's **Store** tab and install **DeckyReshade**.

Plugins from the official store stay installed, but get no update offers while this channel is selected. To go back, set **Store channel** to **Default**.

### From a ZIP file

1. Download `DeckyReshade-<version>.zip` from [Releases](https://github.com/Rayekkk/DeckyReshade/releases/latest).
2. In **Decky → Settings → General**, turn on **Developer mode**.
3. Open **Developer**, choose **Install Plugin from ZIP** and select the file.

The plugin is called **DeckyReshade** in Decky's menu; its page is titled **ReShade**.

### Updating and uninstalling

- **Update:** open **About → Check for updates** and choose **Update to &lt;version&gt;**. Nothing is installed without your confirmation. Your games stay set up.
- **Uninstall:** press **Games → Turn off ReShade in all games**, then **Troubleshooting → Remove downloaded files**. Then remove the plugin in **Decky Settings → Plugins**.

## Quick start

1. Open **DeckyReshade** in Decky and follow the setup. The recommended choices are fine for single-player games.
2. Start a game, open the plugin, choose the game at the top and turn on **ReShade in this game**.
3. Restart the game and press **Home** to open ReShade. Without a keyboard, map Home to a back button in the game's controller layout.
4. After you quit, the game's page shows whether ReShade started and what failed.

## Common problems

| What you see | What to do |
|---|---|
| "ReShade has not started in this game yet" after playing | Pick the **Executable** marked *running now* while the game runs, or another **Graphics API** |
| "No Windows executable found" | Steam runs the native Linux version. Force Proton in the game's compatibility settings |
| "Start the game once first…" | Start the game, quit it and try again |
| Washed-out or too bright HDR | Turn on HDR in Steam's display settings, and use AutoHDR or RenoDX, not both |
| "AutoHDR could not switch … to HDR" | AutoHDR does not work with this game. Turn it off, or use a RenoDX mod if there is one |

More answers are in the [full guide](docs/GUIDE.md#troubleshooting). Still stuck? Use **Troubleshooting → Save report to Downloads** and attach the file to a [new issue](https://github.com/Rayekkk/DeckyReshade/issues), with the name of the game.

## Documentation

- [Guide](docs/GUIDE.md): every page and option, [troubleshooting](docs/GUIDE.md#troubleshooting) and
  [what was tested](docs/GUIDE.md#what-was-tested)
- [HDR: AutoHDR and RenoDX](docs/GUIDE.md#hdr-autohdr-and-renodx) and [launch options](docs/GUIDE.md#launch-options)
- [How it works](docs/GUIDE.md#how-it-works): downloads and checksums, the files placed next to a game, Wine
  settings and Engine.ini
- [Uninstalling and cleaning a game by hand](docs/GUIDE.md#uninstalling), [changelog](CHANGELOG.md)
- [Building from source](docs/GUIDE.md#development)

## AI disclosure

Most of this code was written by AI. What I tested, and what I haven't, is listed under [Requirements](#requirements), and every release is in the [changelog](CHANGELOG.md). I'm an IT engineer, I know what this code does, and I run it on my own hardware. Bugs are on me, not the AI.

## About this project

Released under [GPL-3.0-or-later](LICENSE) with [additional terms](ADDITIONAL-TERMS.md). The logo and banner are not covered by it, see [NOTICE](NOTICE), which also lists the licenses of other code. Thanks to crosire for ReShade and to the other [people and projects](docs/GUIDE.md#credits) it builds on. Not affiliated with ReShade, RenoDX or Valve.
