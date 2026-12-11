<p><img src="docs/banner.png" alt="DeckyReshade: ReShade, AutoHDR and RenoDX on SteamOS" width="100%"></p>

<div align="center">

[![Release](https://img.shields.io/github/v/release/Rayekkk/DeckyReshade?label=release&style=flat-square&logoColor=white&logo=github&color=C2410C)](https://github.com/Rayekkk/DeckyReshade/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/Rayekkk/DeckyReshade/total?label=downloads&style=flat-square&logoColor=white&color=15803D&logo=data%3Aimage%2Fsvg%2Bxml%3Bbase64%2CPHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAyNCAyNCIgZmlsbD0iI2ZmZiI%2BPHBhdGggZD0iTTkgMmg2djhoNWwtOCA4LTgtOGg1ek0zIDIwaDE4djJIM3oiLz48L3N2Zz4%3D)](https://github.com/Rayekkk/DeckyReshade/releases)
[![Last commit](https://img.shields.io/github/last-commit/Rayekkk/DeckyReshade?label=last%20commit&style=flat-square&logoColor=white&logo=git&color=0969DA)](https://github.com/Rayekkk/DeckyReshade/commits/main)
[![License](https://img.shields.io/github/license/Rayekkk/DeckyReshade?label=license&style=flat-square&logoColor=white&logo=opensourceinitiative&color=9A6700)](LICENSE)<br>
[![Tested on](https://img.shields.io/badge/tested_on-Legion_Go_2_%7C_Legion_Go_S-6E40C9?style=flat-square&logoColor=white&logo=lenovo)](#requirements)
[![SteamOS 3.9.5 or newer](https://img.shields.io/badge/SteamOS-3.9.5%2B-0E7490?style=flat-square&logoColor=white&logo=steam)](#requirements)

**ReShade for Windows games on SteamOS, set up from Gaming Mode.** Turn on ReShade, AutoHDR or a RenoDX HDR mod per game. DeckyReshade finds the right files, downloads everything from its authors and can undo every change. No launch options needed.

[Features](#features) · [Requirements](#requirements) · [Installation](#installation) · [Quick start](#quick-start) · [Common problems](#common-problems) · **[Full guide](docs/GUIDE.md)**

</div>

<table>
<tr>
<td align="center" width="33%"><a href="docs/screenshots/game.png"><img src="docs/screenshots/game.png" alt="Page of Satisfactory with ReShade on and a RenoDX mod"></a><br><a href="docs/GUIDE.md#games">A game</a></td>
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

- **[ReShade per game](docs/GUIDE.md#games):** one switch. The executable and graphics API are read from the game, and you can change both.
- **[RenoDX](docs/GUIDE.md#hdr-autohdr-and-renodx):** shows which of your games have an HDR mod, with its status and notes, and installs it.
- **[AutoHDR](docs/GUIDE.md#hdr-autohdr-and-renodx):** HDR for SDR games on an HDR screen.
- **[Shader packages](docs/GUIDE.md#shaders):** the same list as in ReShade's own installer, shared by all games.
- **[ReShade updates](docs/GUIDE.md#reshade-version):** new versions reach every game by themselves, or you keep a fixed one.
- **[Status and logs](docs/GUIDE.md#troubleshooting):** each game shows when ReShade last started and what failed.
- **[Clean removal](docs/GUIDE.md#uninstalling):** only the plugin's own files are removed, and changed game files are put back.

> [!WARNING]
> Files added to a game's folder can get you banned in games with anti-cheat. DeckyReshade shows a red warning on their pages.

## Requirements

| Requirement | Details |
|---|---|
| **Device** | A SteamOS handheld. Tested on the **Legion Go 2** and **Legion Go S** |
| **System** | SteamOS in Gaming Mode, tested on 3.9.5 |
| **Plugin loader** | [Decky Loader](https://decky.xyz) |
| **Games** | Windows games run through Proton. Native Linux and [Vulkan games](docs/GUIDE.md#what-works-and-what-does-not) do not work |
| **HDR** | For AutoHDR and RenoDX: an HDR screen, with HDR turned on in Steam's display settings |

Not checked yet: DirectX 8, 9 and 10 games, non-Steam games, and how AutoHDR looks (I only confirmed in the logs that it turns HDR on).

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

The plugin is called **ReShade** in Decky's menu.

### Updating and uninstalling

- **Update:** open **About → Check for updates** and choose **Update to &lt;version&gt;**. Nothing is installed without your confirmation. Your games stay set up.
- **Uninstall:** press **Games → Turn off ReShade in all games**, then **Troubleshooting → Remove downloaded files**. Then remove the plugin in **Decky Settings → Plugins**.

## Quick start

1. Open **ReShade** in Decky and follow the setup. The recommended choices are fine for single-player games.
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

## AI disclosure

Most of this code was written by AI. What I tested, and what I haven't, is listed under [Requirements](#requirements), and every release is in the [changelog](CHANGELOG.md). I'm an IT engineer, I know what this code does, and I run it on my own hardware. Bugs are on me, not the AI.

## About this project

Released under the [BSD 3-Clause](LICENSE) license; other licenses are listed in [NOTICE](NOTICE). Thanks to crosire for ReShade and to the other [people and projects](docs/GUIDE.md#credits) it builds on. Not affiliated with ReShade, RenoDX or Valve.
