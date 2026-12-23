# Backend comparison with DeckyReshade 1.1.0

Each case gives the Python backend of 1.1.0 and the Rust backend the same calls in the same sandbox and compares
their answers, the files they write (bytes and modes, the game folders and Wine prefixes included) and the programs
they run (none). Run in WSL or Linux, Python 3.14, with `tools/compare/diff.py` of a
DeckyKit-RS checkout next to this repository, from a checkout on a
Linux file system (a Windows drive under WSL keeps no file modes):

```sh
git archive 1.1.0 | tar -x -C ~/reshade-1.1.0   # the version in plugin.json set to the Rust build's (2.0.0),
                                                # and ReShade 6.9.1 added to KNOWN in reshade_release.py
python3.14 tests/diff/fixtures.py               # writes the cases into tests/diff/build/
python3.14 ../DeckyKit-RS/tools/compare/diff.py tests/diff/build/main.json --python ~/reshade-1.1.0 --rust bin/backend-x86_64
```

`fixtures.py` is where the cases are written down. Game records and ReShade.ini name absolute paths, so the cases
name diff.py's sandbox for the user who runs `fixtures.py` (`/tmp/drl-diff-<uid>`). diff.py gives the Rust side only
its program, so the case points `DECKY_PLUGIN_DIR` at a copy of `plugin.json` in the sandbox's home. The real shader
compilers and AutoHDR add-on (checked by their SHA-256) and the RenoDX wiki's list are downloaded once into
`~/.cache/deckyreshade-diff`; the ReShade DLLs of the offline cases are stand-ins (only their presence is checked).

- `main`: a library with Direct3D 9/11/12, OpenGL and Vulkan games, a Unity game, an Unreal game, a native game, a
  shortcut, Steam's tools and a manifest that leads out of the library; every method with missing, extra and
  wrong arguments, every refusal, games turned on (AutoHDR, the Wine setting, a game's own Wine setting left alone,
  a game's own DLL refused, its compiler set aside and put back, its ReShade.ini changed in
  place), turned on again unchanged and with another API, the version and settings switched, launch options instead
  of Wine, sessions judged (missed twice), logs, Remove downloaded files refused, every game turned off (only
  ReShade.ini and the presets stay), unload.
- `enabled`: the same games turned on and left so: the files in the game folders and prefixes are compared. The
  record of games set up holds the time each was turned on, so there files are compared by their text with that
  time left out.
- `damaged`: a damaged record of games set up without a good copy (every change refused), damaged settings, a
  damaged shader index, a RenoDX list with a link from an unknown host, no ReShade yet.
- `byhand`: files edited by hand and still whole (another order, keys no version writes, `0100` as an App ID, `1.0`,
  a switch as `0`), each kind of change made once: what a change does not touch stays as it was. Two differences are
  intended: a key the plugin does not know stays in `settings.json`, which 1.1.0 dropped, and a count of missed sessions
  typed in as `1.0` goes on as `2` instead of `2.0`.
- `recovered`: the record comes back from its last good copy; a DLL the user swapped in since stays when the game is
  turned off; a game that is gone.
- `network`: real downloads from the same sources as 1.1.0 (needs the network; each side downloads everything):
  ReShade from reshade.me (both builds and an older version), the compilers, AutoHDR, ReShade's shader list and
  packages (installed, removed, updated), the RenoDX list and two RenoDX add-ons (one through GitHub's API, one
  for an Unreal game whose Engine.ini is changed and put back), the version check and the plugin's own update check.

Left out of the comparison: the plugin's own log (its lines and file differ: `plugin` in `get_logs` and the
report), `enabled_at`, the time in a Wine setting's section, the name of a `.corrupt-*` copy, and in `network` the
times of the checks (`checked_at`, `fetched_at`). In `network` the only difference left is `renodx.json` (and its
last-good copy), whose `fetched_at` is a time; its mods were compared once by hand and are the same (1086 of them).
`save_report` is not in a case: the report holds the plugin's log and the time.

In `main` and `enabled` two differences are intended: the game's own `ReShade.ini` (Gamma) keeps its mode, which 1.1.0 set to
0644, and messages that send the user to a switch or the RenoDX list name the ReShade version page, where 1.1.0 said
"Settings". In `recovered` too: `get_game` lists the swapped DLL in `others`.

Known differences from 1.1.0, not in the cases:

- A call with arguments of a wrong type or a wrong number of them (`main` has some; the panel sends none) gets
  `Unexpected error. Details are in the Decky log.` and changes nothing. 1.1.0 named Python's exception class there,
  refused some wrong types in words of its own and took others (`100.0` or `true` as an App ID).
- The list of games set up is taken or refused as in 1.1.0. A field 1.1.0 did not check has its default when it is of a
  wrong kind (a game whose `enabled_at` is no text counts as half turned on, and the next start turns it off), and stays
  in the file as it is. An App ID above 64 bits counts as damage.
- A game whose entry does not say whether it had an `Engine.ini` (`existed` missing) can be turned off: the file and the
  original beside it stay and are named among those kept. 1.1.0 failed with KeyError there.
- An executable or a game folder whose path is not UTF-8: 1.1.0 offered it with `\udcXX` escapes and then failed to save
  the game when it was turned on; the Rust backend turns it on and keeps each of those bytes in the list as NUL and a
  private-use character (`backend/src/paths.rs`). A UTF-8 path is written as 1.1.0 wrote it, whatever is in it.
  After going back to 1.1.0, a version switch there can stop at a game in a folder that is not UTF-8; deliberate.
- The Wine setting of an OpenGL or DirectX 10 game is in the list on the disk before it is in `user.reg`; 1.1.0 did it the
  other way round, so a stop between the two left the setting there for good. A game that was on without one and is cut
  off there is turned off at the next start.
- Two games over one folder, and a new build that is in the list but did not get written: turning the first one off gives
  the other the SHA-256 of the DLL that is there, so turning that one off takes it out and puts another ReShade back.
  1.1.0 took the files away from both games when the first was turned off, and never set another ReShade aside: it
  refused the folder.
- An empty SHA-256 of a DLL set aside, typed into the list, counts as set aside: replacing it is not asked about again.
- After a file that could not be removed while a game changed its API, `theirs` can stand before `backups` in the
  game's entry instead of after it.
- Keys the plugin does not know stay in `settings.json` too; 1.1.0 kept them only in its other files.
- A `"` or `\` in a Steam game's name, folder or library path is read as Steam escapes it (`\"`, `\\`); 1.1.0 left such
  a game out or showed a damaged name.
- A game's `ReShade.ini` with search paths above every section and no `[GENERAL]` gets ours added to them at once; 1.1.0
  wrote the key a second time. Only `\n`, `\r\n` and `\r` end a line of `ReShade.ini` and `Engine.ini`; 1.1.0 also split
  lines at U+000B, U+000C, U+001C to U+001E, U+0085, U+2028 and U+2029.
- Another ReShade in the place of the plugin's has its own refusal, `get_game` lists such a DLL in `others`, and `enable_game`
  takes `replace` to set it aside; a version switch names the games it left alone because of it. 1.1.0 refused it like any
  other file and skipped such a game without a word.
- `get_game` with a picked RenoDX mod that is not in the list gives the matched one; 1.1.0 gave none.
- A start checks for a new ReShade after the library scan, so a game that moved gets it too; 1.1.0 started both at once.
- With "latest", a start moves the games to a newer ReShade the plugin knows even when reshade.me was asked less than a day
  ago; 1.1.0 waited for the day to end. `recovered` has a fixed version because of it.
- With no list of games that can be read, a start does not check for a new ReShade; 1.1.0 did, and cleared the message.
- A start finishes a switch of the build or version that was cut off after its setting was saved, and the install of a
  shader package cut off while its files were moved in; 1.1.0 left both as they were.
- With the standard build installed, a start takes the `addon` setting as off, also when the settings file is lost or says
  on; 1.1.0 showed the setting while the games had the standard build.
- `enable_game` is refused when the game was turned on, off or changed while the call waited for its download; 1.1.0 put
  its own choice over the newer one.
- The message after a switch that did not reach every game also mentions AutoHDR and RenoDX, and the one about a session
  without HDR a screen that has none.
- A comma in a folder name in the search paths of `ReShade.ini` stays written as `,,`, as ReShade does it, in the user's
  folders and in ours; 1.1.0 made it a single comma, which ReShade reads as two folders.
- A game set up with Engine.ini is not turned off while a process runs in its prefix; 1.1.0 put the original back, and the
  game wrote the plugin's values again when it exited.
- A game's folder that is a link leading nowhere, or was the only one in what can be the empty mount point of a drive (not
  in the home folder, a library's `common` or a mounted drive), counts as out of reach: the entry stays, and turning off
  is refused. 1.1.0 forgot the game.
- A prefix behind a link that leads nowhere counts as out of reach too: with a Wine setting in it turning off is refused,
  with an Engine.ini the entry stays, half off. 1.1.0 took both for deleted.
- A file that cannot be removed, read or put back when a game is turned off is a refusal that names it, and the entry
  stays, half off, for the next try or the next start; 1.1.0 named the file among those kept and forgot the game.
- A game that went from its folder between the checks of `enable_game` and its work on the files is refused before any
  change; 1.1.0 failed at the first write. `disable_game` scans the library first when the game's folder is not there; 1.1.0 forgot a moved game.
- A game whose program folder was deleted is turned off; 1.1.0 refused it as out of reach.
- An `Engine.ini` that is a link stays one, and the file it leads to gets its text back, once it is there; 1.1.0 put a file
  in its place.
- An app manifest whose appid has non-ASCII digits is skipped (1.1.0 read them as digits).
- A `shortcuts.vdf` nested more than 900 levels deep is skipped (1.1.0 failed the library scan with RecursionError);
  a shortcut entry that is not a map is skipped (1.1.0 failed the scan).
- The RenoDX wiki: a section of engine mods starting with `[` is read (1.1.0 failed the list with IndexError);
  a mod in `renodx.json` that cannot be read is left out, and the others stay. In `damaged`, `get_game` gives the
  fields that a mod typed into that file lacks as empty texts; 1.1.0 left them out.
- GitHub's answer with `assets` that is not a list gives "not found" instead of an unexpected error.
- ReShade's package list: corner cases of Python's `configparser` with Unicode white space; a package whose address
  the download would refuse (a user name, a port other than 443, a `#`) is left out of the list.
- Downloads check TLS against Mozilla's root certificates instead of the system's.
- An unexpected error is answered as `Unexpected error. Details are in the Decky log.`; 1.1.0 named Python's exception
  class there.
