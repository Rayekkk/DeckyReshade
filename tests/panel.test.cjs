// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// The panel's real TSX with controlled hooks, RPC calls and timers (DeckyKit's frontend_harness.cjs).
const test = require('node:test');
const assert = require('node:assert/strict');
const { harness, all, find, findText, settle } = require('./frontend_harness.cjs');

const ok = (state, extra = {}) => ({ ok: true, state, ...extra });
const god = { appid: 70, name: 'God of War', nonsteam: false, renodx: 'working' };
const state = (over = {}) => ({
  version: '0.1.0', home: '/home/deck',
  reshade: { installed: '6.8.0', addon: true, latest: '6.8.0', known: '6.8.0', newer_than_known: null,
    update_available: false, check_error: '',
    versions: ['6.8.0', '6.5.1'], autohdr_ready: true },
  job: { task: '', error: '' }, settings: { addon: true, version: 'latest', use_launch_options: false },
  launch_options: { dxgi: 'WINEDLLOVERRIDES="d3dcompiler_47=n,b;dxgi=n,b" %command%',
    d3d11: 'WINEDLLOVERRIDES="d3dcompiler_47=n,b;d3d11=n,b" %command%' },
  renodx: { count: 1, fetched_at: 0, error: '' }, scanned: true,
  games: [god, { appid: 80, name: 'Hades', nonsteam: false, renodx: 'wip' }],
  enabled: [{ appid: 70, name: 'God of War', api: 'dxgi', exe: 'GoW.exe', bits: 64, autohdr: false, renodx: 'God of War (2018)' }],
  shaders: { installed: ['standard-effects'], packages: null }, ...over,
});
const mod = { name: 'God of War (2018)', maintainer: 'Ritsu', status: 'working', note: '', files: ['64'], page: '', host: 'clshortfuse.github.io' };
const gameInfo = (over = {}) => ({
  ok: true, candidates: [{ exe: 'GoW.exe', bits: 64 }], exe: 'GoW.exe', bits: 64, detected_api: 'dxgi', detected_how: 'imports',
  anticheat: false, enabled: true, api: 'dxgi', autohdr: false,
  renodx: { installed: 'God of War (2018)', auto: 'God of War (2018)', mod },
  log: { found: false, modified: 0, version: '', errors: [], warnings: 0 }, ...over,
});

/** The panel with `running` as Steam's running game (set h.running); h.applied: launch options written to Steam
 * (never), h.copied: text put on the clipboard. */
function panel(globals = {}, options = {}) {
  const applied = [], modals = [], copied = [];
  const h = harness({
    ...options,
    ui: { Router: { get MainRunningApp() { return h.running; } }, showModal: m => { modals.push(m); } },
    globals: {
      SteamClient: {
        Apps: {
          SetAppLaunchOptions(appid, value) { applied.push([appid, value]); },
        },
        GameSessions: { RegisterForAppLifetimeNotifications() { return { unregister() {} }; } },
      },
      navigator: { clipboard: { async writeText(text) { copied.push(text); } } },
      ...globals,
    },
  });
  h.running = null;
  h.applied = applied;
  h.copied = copied;
  h.modals = modals;
  return h;
}

const labels = (tree, type) => all(tree).filter(n => n.type === type).map(n => n.props.label);
const button = (tree, label) => all(tree).find(n => n.type === 'ButtonItem'
  && ([].concat(n.props.children).includes(label) || [].concat(n.props.children).join('') === label));
const click = (tree, label) => {
  const b = button(tree, label);
  assert.ok(b, `button ${label}`);
  assert.ok(!b.props.disabled, `${label} enabled`);
  b.props.onClick();
};

/** Open the menu afresh: the state, then the library scan every open starts. */
async function open(h, s) {
  h.remount();
  h.respond('get_state', ok(s));
  await settle();
  h.render();
  h.respond('scan_games', ok(s));
  await settle();
  return h.render();
}

test('main page: categories, and This game only while a game runs', async () => {
  const h = panel();
  let tree = await open(h, state());
  assert.deepEqual(labels(tree, 'Field'), ['Games', 'Shaders', 'ReShade version', 'Troubleshooting', 'About']);
  h.running = { appid: 80 };
  tree = await open(h, state());
  assert.equal(labels(tree, 'Field')[0], 'This game: Hades');
  // reopening the menu in game starts on the main page, not on the page left open last time
  find(tree, 'Field', 'This game: Hades').props.onActivate();
  h.render();
  tree = await open(h, state());
  assert.equal(labels(tree, 'Field')[0], 'This game: Hades');
  assert.ok(!find(tree, 'ToggleField', 'ReShade in this game'), 'opens on the main page');
});

test('Games -> a game page shows where a RenoDX mod comes from before it is installed', async () => {
  const h = panel();
  let tree = await open(h, state());
  find(tree, 'Field', 'Games').props.onActivate();
  tree = h.render();
  assert.ok(find(tree, 'Field', 'God of War'), 'the game list shows the library');
  find(tree, 'Field', 'God of War').props.onActivate();
  h.render();
  h.respond('get_game', gameInfo({ renodx: { installed: '', auto: 'God of War (2018)', mod } }));
  await settle();
  tree = h.render();
  assert.match(String(find(tree, 'ToggleField', 'Use the RenoDX mod').props.description), /clshortfuse\.github\.io/);
});

test('a dropdown menu outside the QAM: the panel comes back on the game page and takes the choice', async () => {
  const h = panel();
  h.running = { appid: 80 };
  const two = { candidates: [{ exe: 'GoW.exe', bits: 64 }, { exe: 'Launcher.exe', bits: 64 }] };
  let tree = await open(h, state());
  find(tree, 'Field', 'This game: Hades').props.onActivate();
  h.render();
  h.respond('get_game', gameInfo({ ...two, enabled: false, api: null, renodx: { installed: '', auto: '', mod: null } }));
  await settle();
  // ReShade off: an API picked first is kept when the executable is changed through another menu
  find(h.render(), 'DropdownItem', 'Graphics API').props.onChange({ data: 'd3d11' });
  h.render();
  const menu = find(h.render(), 'DropdownItem', 'Executable');
  let shown = false;
  menu.props.onMenuWillOpen(() => { shown = true; });
  assert.ok(shown, 'the menu still opens');
  h.unmount();  // Decky unmounts the panel while Steam shows the menu
  menu.props.onChange({ data: 'Launcher.exe' });
  h.remount();
  h.respond('get_state', ok(state()));
  await settle();
  h.render();
  // back from a menu: no new library scan (only a new open of the QAM scans)
  h.respond('get_game', gameInfo({ ...two, enabled: false, api: null, renodx: { installed: '', auto: '', mod: null } }));
  await settle();
  tree = h.render();
  assert.ok(find(tree, 'ToggleField', 'ReShade in this game'), 'back on the game page, not the main page');
  await settle();
  h.render();
  assert.deepEqual(h.calls.filter(c => c.name === 'get_game').map(c => c.args[1]), ['', '', 'Launcher.exe'],
    'the choice made in the menu loads the other executable');
  h.respond('get_game', gameInfo({ ...two, exe: 'Launcher.exe', enabled: false, api: null,
    renodx: { installed: '', auto: '', mod: null } }));
  await settle();
  tree = h.render();
  assert.equal(find(tree, 'DropdownItem', 'Executable').props.selectedOption, 'Launcher.exe');
  assert.equal(find(tree, 'DropdownItem', 'Graphics API').props.selectedOption, 'd3d11');
  // a menu left without a choice, then the QAM opened afresh: the main page again
  find(tree, 'DropdownItem', 'Graphics API').props.onMenuWillOpen(() => {});
  h.remount();
  h.respond('get_state', ok(state()));
  await settle();
  h.render();
  assert.ok(!h.calls.slice(-2).some(c => c.name === 'scan_games'), 'back from a menu: no library scan');
  h.respond('get_game', gameInfo({ ...two, enabled: false, api: null, renodx: { installed: '', auto: '', mod: null } }));
  await settle();
  tree = h.render();
  assert.ok(find(tree, 'ToggleField', 'ReShade in this game'), 'right after a menu: still the game page');
  tree = await open(h, state());
  assert.ok(!find(tree, 'ToggleField', 'ReShade in this game'), 'a fresh open: the main page');
});

test('the way to open ReShade is on the page also after it is on; a Vulkan game says why it cannot be', async () => {
  const h = panel();
  h.running = { appid: 80 };
  const none = { installed: '', auto: '', mod: null };
  let tree = await open(h, state());
  const shown = async info => {
    tree = await open(h, state());
    find(tree, 'Field', 'This game: Hades').props.onActivate();
    h.render();
    h.respond('get_game', gameInfo({ renodx: none, ...info }));
    await settle();
    return h.render();
  };
  tree = await shown({});
  assert.ok(findText(tree, 'press Home to open ReShade and pick effects there; a new game starts with none on. No keyboard?'));
  tree = await shown({ autohdr: true });  // its first preset has one effect on
  assert.ok(findText(tree, 'pick effects there. No keyboard?'));
  tree = await shown({ enabled: false, api: null });
  assert.ok(findText(tree, 'Then restart the game and press Home'));
  tree = await shown({ enabled: false, api: null, detected_api: 'vulkan' });
  const toggle = find(tree, 'ToggleField', 'ReShade in this game').props;
  assert.equal(toggle.disabled, true);
  assert.match(String(toggle.description), /uses Vulkan, which is not supported.*Graphics API below/);
  assert.equal(findText(tree, 'press Home'), undefined);
  find(tree, 'DropdownItem', 'Graphics API').props.onChange({ data: 'd3d11' });
  h.render();
  tree = h.render();
  assert.equal(find(tree, 'ToggleField', 'ReShade in this game').props.disabled, false);
  assert.ok(findText(tree, 'press Home'));
});

test('HDR: HDR off in Steam is said with a way there, and AutoHDR tells what the last start did', async () => {
  const h = panel({ settingsStore: { m_ClientSettings: { gamescope_hdr_enabled: false } } });
  h.running = { appid: 80 };
  let tree = await open(h, state());
  find(tree, 'Field', 'This game: Hades').props.onActivate();
  h.render();
  const log = { found: true, modified: 0, version: '6.8.0', errors: [], warnings: 0, autohdr: 'off' };
  h.respond('get_game', gameInfo({ autohdr: true, renodx: { installed: '', auto: '', mod: null }, log }));
  await settle();
  tree = h.render();
  assert.ok(button(tree, 'Open display settings'));
  assert.ok(findText(tree, 'On a screen with HDR, turn it on'));
  assert.ok(findText(tree, 'does not work with every game'));
  // HDR on in Steam: no warning row
  const on = panel({ settingsStore: { m_ClientSettings: { gamescope_hdr_enabled: true } } });
  on.running = { appid: 80 };
  tree = await open(on, state());
  find(tree, 'Field', 'This game: Hades').props.onActivate();
  on.render();
  on.respond('get_game', gameInfo({ autohdr: true, renodx: { installed: '', auto: '', mod: null }, log: { ...log, autohdr: 'on' } }));
  await settle();
  tree = on.render();
  assert.equal(button(tree, 'Open display settings'), undefined);
  assert.ok(findText(tree, 'The last start was in HDR.'));
  // the add-on reports the same for a screen without HDR and for HDR that is off
  tree = await open(on, state());
  find(tree, 'Field', 'This game: Hades').props.onActivate();
  on.render();
  on.respond('get_game', gameInfo({ autohdr: true, renodx: { installed: '', auto: '', mod: null }, log: { ...log, autohdr: 'no_hdr' } }));
  await settle();
  tree = on.render();
  assert.ok(findText(tree, 'or this screen has no HDR.'));
  // a preset of the user's is left alone: what to switch in it is said for each kind of HDR
  assert.ok(findText(tree, 'already had its own ReShade preset, turn on the AdvancedAutoHDR effect'));
  assert.equal(findText(tree, 'turn it off there'), undefined);
  tree = await open(on, state());
  find(tree, 'Field', 'This game: Hades').props.onActivate();
  on.render();
  on.respond('get_game', gameInfo());
  await settle();
  tree = on.render();
  assert.ok(findText(tree, 'If the AdvancedAutoHDR effect is on in ReShade (Home), turn it off there'));
  assert.equal(findText(tree, 'turn on the AdvancedAutoHDR'), undefined);
});

test('an engine-wide RenoDX mod says what it is, and why when it cannot be installed from here', async () => {
  const h = panel();
  h.running = { appid: 80 };
  let tree = await open(h, state());
  find(tree, 'Field', 'This game: Hades').props.onActivate();
  h.render();
  const unity = { ...mod, name: 'Hades (Unity Engine)', engine: 'Unity Engine', note: 'Use DX11', host: 'github.com/notvoosh' };
  h.respond('get_game', gameInfo({ enabled: false, renodx: { installed: '', auto: unity.name, mod: unity } }));
  await settle();
  tree = h.render();
  assert.match(String(find(tree, 'ToggleField', 'Use the RenoDX mod').props.description), /Unity Engine mod from github\.com\/notvoosh/);
  const note = all(tree).find(n => n.type === 'ModNote' || (n.type === 'div' && [].concat(n.props.children).includes('Use DX11')));
  assert.ok(note, 'the note from its table, in a frame');
  assert.match(note.props.style.border, /#73e3c0/, 'green: marked working');
  const wip = { ...unity, status: 'wip' };
  find(tree, 'DropdownItem', 'Executable').props.onChange({ data: 'GoW.exe' });
  h.render();
  h.respond('get_game', gameInfo({ enabled: false, renodx: { installed: '', auto: unity.name, mod: wip } }));
  await settle();
  tree = h.render();
  const yellow = all(tree).find(n => n.type === 'div' && [].concat(n.props.children).includes('Use DX11'));
  assert.match(yellow.props.style.border, /#f5c96b/, 'yellow: still being tested');
  // anything else (broken, abandoned, superseded): red, and the status line only says it is not marked working
  const broken = { ...unity, status: 'other', note: 'Use the Luma Framework mod below', files: [] };
  find(tree, 'DropdownItem', 'Executable').props.onChange({ data: 'GoW.exe' });
  h.render();
  h.respond('get_game', gameInfo({ enabled: false, renodx: { installed: '', auto: unity.name, mod: broken } }));
  await settle();
  tree = h.render();
  const red = all(tree).find(n => n.type === 'div' && [].concat(n.props.children).includes('Use the Luma Framework mod below'));
  assert.match(red.props.style.border, /#ff9ca6/);
  const field = find(tree, 'Field', 'RenoDX mod');
  assert.ok(all(field).includes(red), 'the frame is at the bottom of the RenoDX mod field, not under the switch');
  assert.ok(findText(tree, 'Not marked working in the RenoDX list.'));
  // an Unreal Engine game whose list asks for Engine.ini: the switch says the plugin sets it up and puts it back
  const ue = { ...mod, name: 'Hades (Unreal Engine Extended)', engine: 'Unreal Engine Extended', note: 'Engine.ini',
    engine_ini: { SystemSettings: { 'r.HDR.EnableHDROutput': '1' } }, settings: { renodx: { Set_Path: '0' } } };
  find(tree, 'DropdownItem', 'Executable').props.onChange({ data: 'GoW.exe' });
  h.render();
  h.respond('get_game', gameInfo({ enabled: false, renodx: { installed: '', auto: ue.name, mod: ue } }));
  await settle();
  tree = h.render();
  assert.match(String(find(tree, 'ToggleField', 'Use the RenoDX mod').props.description),
    /turns on HDR in the game's Engine\.ini \(read-only, as the RenoDX list asks\) and sets Upgrade Path to Off; turning the mod off puts only Engine\.ini back\. /);
  const linkOnly = { ...unity, files: [], page: 'https://github.com/clshortfuse/renodx/wiki/Mods' };
  find(tree, 'DropdownItem', 'Executable').props.onChange({ data: 'GoW.exe' });
  h.render();
  h.respond('get_game', gameInfo({ enabled: false, renodx: { installed: '', auto: unity.name, mod: linkOnly } }));
  await settle();
  tree = h.render();
  assert.match(String(find(tree, 'ToggleField', 'Use the RenoDX mod').props.description), /needs steps for this game that DeckyReshade cannot take/);
});

test('the ReShade version picked in a menu outside the QAM is still applied, on the same page', async () => {
  const h = panel();
  let tree = await open(h, state());
  find(tree, 'Field', 'ReShade version').props.onActivate();
  tree = h.render();
  const menu = find(tree, 'DropdownItem', 'Version');
  menu.props.onMenuWillOpen(() => {});
  h.unmount();  // Decky unmounts the panel while Steam shows the menu
  menu.props.onChange({ data: '6.5.1' });
  h.remount();
  await settle();
  h.render();
  assert.deepEqual(h.calls.filter(c => c.name === 'set_version').map(c => c.args), [['6.5.1']]);
  h.respond('get_state', ok(state()));
  await settle();
  assert.ok(find(h.render(), 'DropdownItem', 'Version'), 'back on the ReShade version page');
});

test('a session warning is titled by what happened: AutoHDR left in SDR is no "ReShade did not start"', async () => {
  let lifetime;
  const h = panel({ SteamClient: { Apps: {}, GameSessions: {
    RegisterForAppLifetimeNotifications(fn) { lifetime = fn; return { unregister() {} }; } } } });
  h.exports.default();
  lifetime({ bRunning: false, unAppID: 70 });
  await settle();
  h.respond('session_ended', { ok: true, managed: true, loaded: true, warning: 'AutoHDR could not switch God of War to HDR.' });
  await settle();
  lifetime({ bRunning: false, unAppID: 70 });
  await settle();
  h.respond('session_ended', { ok: true, managed: true, loaded: false, warning: 'ReShade did not start in God of War twice in a row.' });
  await settle();
  assert.deepEqual(h.toasts.map(t => t.title), ['DeckyReshade', 'ReShade did not start']);
});

test('a Steam without the game start and end event does not stop the plugin from loading', () => {
  const h = panel({ SteamClient: { Apps: {} } });
  h.exports.default().onDismount();
});

test('a game page: a failed read offers Try again, a game that cannot be supported only says why', async () => {
  const h = panel();
  let tree = await open(h, state());
  find(tree, 'Field', 'Games').props.onActivate();
  find(h.render(), 'Field', 'God of War').props.onActivate();
  h.render();
  h.fail('get_game', new Error('plugin not loaded'));
  await settle();
  tree = h.render();
  assert.ok(find(tree, 'Field', 'Game details unavailable'));
  click(tree, 'Try again');
  h.render();
  h.respond('get_game', { ok: false, unsupported: true,
    error: "No Windows executable found in this game's folder (a native Linux game?)." });
  await settle();
  tree = h.render();
  assert.match(String(find(tree, 'Field', 'Game not supported').props.description), /native Linux game/);
  assert.equal(button(tree, 'Try again'), undefined, 'retrying cannot help');
});

test('standard build: what is on can be turned off, and a change drops what cannot run', async () => {
  const h = panel();
  h.running = { appid: 80 };
  const standard = state({ reshade: { ...state().reshade, addon: false }, settings: { ...state().settings, addon: false } });
  let tree = await open(h, standard);
  find(tree, 'Field', 'This game: Hades').props.onActivate();
  h.render();
  h.respond('get_game', gameInfo({ autohdr: true }));
  await settle();
  tree = h.render();
  assert.equal(find(tree, 'ToggleField', 'Use the RenoDX mod').props.disabled, false);
  assert.equal(find(tree, 'ToggleField', 'AutoHDR').props.disabled, false);
  find(tree, 'DropdownItem', 'Graphics API').props.onChange({ data: 'd3d11' });
  h.render();
  await settle();
  const enable = h.calls.find(c => c.name === 'enable_game');
  assert.ok(enable, 'changing the API sets the game up again');
  assert.deepEqual(enable.args, [80, 'GoW.exe', 'd3d11', false, '', false]);
  h.respond('enable_game', { ok: true });
  await settle();
  assert.deepEqual([h.applied, h.copied], [[], []], 'launch options are left alone');
});

test('a refused change says why, also on the page', async () => {
  const h = panel();
  h.running = { appid: 80 };
  let tree = await open(h, state());
  find(tree, 'Field', 'This game: Hades').props.onActivate();
  h.render();
  h.respond('get_game', gameInfo({ enabled: false, api: null, renodx: { installed: '', auto: '', mod: null } }));
  await settle();
  find(h.render(), 'DropdownItem', 'Graphics API').props.onChange({ data: 'd3d11' });
  h.render();
  find(h.render(), 'ToggleField', 'ReShade in this game').props.onChange(true);
  await settle();
  h.respond('enable_game', { ok: false, error: 'dxgi.dll already exists in the game folder' });
  await settle();
  h.respond('get_game', gameInfo({ enabled: false, api: null, renodx: { installed: '', auto: '', mod: null } }));
  await settle();
  assert.equal(find(h.render(), 'DropdownItem', 'Graphics API').props.selectedOption, 'd3d11',
    'refused: the API picked by hand stays, so trying again tries the same');
  assert.deepEqual(h.toasts.map(t => t.body), ['dxgi.dll already exists in the game folder']);
  await settle();
  tree = h.render();
  assert.ok(find(tree, 'Field', 'Could not complete'), 'also on the page, until the next action (UI.md §5)');
  find(tree, 'ToggleField', 'ReShade in this game').props.onChange(true);
  tree = h.render();
  assert.equal(find(tree, 'Field', 'Could not complete'), undefined, 'the next action clears it');
});

test('turning ReShade off keeps the API and the mod on the page, and turns no HDR on by itself', async () => {
  const h = panel();
  h.running = { appid: 80 };
  const picked = { ...mod, name: 'Picked' };
  const last = name => h.calls.filter(c => c.name === name).at(-1).args;
  const shown = async info => {
    h.respond('get_game', gameInfo(info));
    await settle();
    return h.render();
  };
  const toggle = async on => {
    find(h.render(), 'ToggleField', 'ReShade in this game').props.onChange(on);
    await settle();
    h.respond(on ? 'enable_game' : 'disable_game', { ok: true, kept: [] });
    await settle();
  };
  const on = { api: 'd3d11', renodx: { installed: 'Picked', auto: '', mod: picked } };
  const off = { enabled: false, api: null, renodx: { installed: '', auto: '', mod: picked } };
  find(await open(h, state()), 'Field', 'This game: Hades').props.onActivate();
  h.render();
  await shown(on);
  await toggle(false);
  assert.deepEqual(last('get_game'), [80, 'GoW.exe', 'Picked'], 'the mod is still the one shown');
  let tree = await shown(off);
  assert.equal(find(tree, 'DropdownItem', 'Graphics API').props.selectedOption, 'd3d11');
  assert.equal(find(tree, 'ToggleField', 'Use the RenoDX mod').props.checked, false);
  await toggle(true);
  assert.deepEqual(last('enable_game'), [80, 'GoW.exe', 'd3d11', false, '', false]);
  // on again: still the mod picked by hand, not the matched one, also for its switch
  assert.deepEqual(last('get_game'), [80, 'GoW.exe', 'Picked']);
  tree = await shown({ ...on, renodx: { installed: '', auto: 'Matched', mod: picked } });
  find(tree, 'ToggleField', 'Use the RenoDX mod').props.onChange(true);
  await settle();
  assert.deepEqual(last('enable_game'), [80, 'GoW.exe', 'd3d11', false, 'Picked', false]);
  h.respond('enable_game', { ok: true });
  await settle();
  // the API it was on with is the one found: "Auto" again, so another executable gets its own
  await shown({ ...on, api: 'dxgi', autohdr: true, renodx: { installed: '', auto: '', mod: null } });
  await toggle(false);
  tree = await shown({ ...off, renodx: { installed: '', auto: '', mod: null } });
  assert.equal(find(tree, 'DropdownItem', 'Graphics API').props.selectedOption, 'auto');
  assert.equal(find(tree, 'ToggleField', 'AutoHDR').props.checked, false);
});

test('a mod that has left the RenoDX list gives way to the matched one when ReShade is turned off', async () => {
  const h = panel();
  h.running = { appid: 80 };
  const matched = { ...mod, name: 'Matched' };
  find(await open(h, state()), 'Field', 'This game: Hades').props.onActivate();
  h.render();
  h.respond('get_game', gameInfo({ renodx: { installed: 'Gone', auto: 'Matched', mod: null } }));
  await settle();
  find(h.render(), 'ToggleField', 'ReShade in this game').props.onChange(false);
  await settle();
  h.respond('disable_game', { ok: true, kept: [] });
  await settle();
  h.respond('get_game', gameInfo({ enabled: false, api: null, renodx: { installed: '', auto: 'Matched', mod: matched } }));
  await settle();
  find(h.render(), 'ToggleField', 'Use the RenoDX mod').props.onChange(true);
  await settle();
  assert.equal(h.calls.filter(c => c.name === 'enable_game').at(-1).args[4], 'Matched');
});

test('AutoHDR turned on while ReShade is off turns both on; refused, the page keeps what was picked', async () => {
  const h = panel();
  h.running = { appid: 80 };
  const off = { enabled: false, api: null, renodx: { installed: '', auto: '', mod: null } };
  find(await open(h, state()), 'Field', 'This game: Hades').props.onActivate();
  h.render();
  h.respond('get_game', gameInfo(off));
  await settle();
  find(h.render(), 'DropdownItem', 'Graphics API').props.onChange({ data: 'd3d11' });
  h.render();
  find(h.render(), 'ToggleField', 'AutoHDR').props.onChange(true);
  await settle();
  assert.deepEqual(h.calls.find(c => c.name === 'enable_game').args, [80, 'GoW.exe', 'd3d11', true, '', false]);
  h.render();
  h.respond('enable_game', { ok: false, error: 'close the game first' });
  await settle();
  h.respond('get_game', gameInfo(off));
  await settle();
  h.render();
  const tree = h.render();
  assert.ok(find(tree, 'Field', 'Could not complete'));
  assert.equal(find(tree, 'ToggleField', 'AutoHDR').props.checked, false);
  assert.equal(find(tree, 'DropdownItem', 'Graphics API').props.selectedOption, 'd3d11');
});

test('another ReShade in the game folder: said, and replaced only with its button', async () => {
  const h = panel();
  h.running = { appid: 80 };
  const off = { enabled: false, api: null, renodx: { installed: '', auto: '', mod: null } };
  const shown = async info => {
    h.respond('get_game', gameInfo(info));
    await settle();
    return h.render();
  };
  let tree = await open(h, state());
  find(tree, 'Field', 'This game: Hades').props.onActivate();
  h.render();
  const label = 'Replace with ReShade 6.8.0';
  tree = await shown({ ...off, others: [{ api: 'dxgi', reshade: true, version: '5.9.2' }] });
  assert.ok(findText(tree, 'has ReShade 5.9.2 that'));
  assert.equal(findText(tree, 'gets no updates'), undefined);
  // only where ReShade would go: with another API picked its file is not in the way
  find(tree, 'DropdownItem', 'Graphics API').props.onChange({ data: 'd3d9' });
  h.render();
  assert.equal(button(h.render(), label), undefined);
  find(h.render(), 'DropdownItem', 'Graphics API').props.onChange({ data: 'auto' });
  h.render();
  click(h.render(), label);
  await settle();
  assert.deepEqual(h.calls.find(c => c.name === 'enable_game').args, [80, 'GoW.exe', 'dxgi', false, '', true]);
  assert.ok(button(h.render(), label).props.disabled, 'not twice');
  h.respond('enable_game', { ok: true });
  await settle();
  // a game set up whose file was replaced since
  tree = await shown({ ...off, enabled: true, api: 'dxgi', others: [{ api: 'dxgi', reshade: true, version: '' }] });
  assert.ok(findText(tree, 'has ReShade that DeckyReshade did not put there, so it gets no updates'));
  assert.ok(button(tree, label));
});

test('a file that is not ReShade in its place is said, with no button', async () => {
  const h = panel();
  h.running = { appid: 80 };
  const tree = await open(h, state());
  find(tree, 'Field', 'This game: Hades').props.onActivate();
  h.render();
  h.respond('get_game', gameInfo({ others: [{ api: 'dxgi', reshade: false, version: '' }] }));
  await settle();
  assert.ok(findText(h.render(), 'dxgi.dll in the game\'s folder was replaced by a file that is not ReShade'));
  assert.equal(button(h.render(), 'Replace with ReShade 6.8.0'), undefined);
});

test('setup wizard: a failed call goes back to the summary; a finished setup shows how to use it', async () => {
  const w = panel();
  let tree = await open(w, state({ reshade: { ...state().reshade, installed: null } }));
  click(tree, 'Start setup'); tree = w.render();
  click(tree, 'With add-ons'); tree = w.render();
  click(tree, 'Next'); tree = w.render();
  assert.ok(find(tree, 'ToggleField', 'Download AutoHDR'), 'AutoHDR step for the add-on build');
  click(tree, 'Next'); tree = w.render();
  click(tree, 'Download and set up'); w.render();
  assert.deepEqual(w.calls.find(c => c.name === 'setup').args, [true, 'latest', true]);
  w.fail('setup', new Error('backend restarting'));
  await settle();
  w.render(); tree = w.render();
  assert.deepEqual(w.toasts.map(t => t.body), ['backend restarting']);
  click(tree, 'Download and set up');  // back on the summary, enabled: not stuck on "Starting…"
  w.render();
  w.respond('setup', ok(state()));
  await settle();
  w.render(); tree = w.render();
  assert.ok(find(tree, 'Field', 'How to use it'), 'the how-to page after setup');
  click(tree, 'Done'); tree = w.render();
  assert.equal(labels(tree, 'Field')[0], 'Games');
});

test('a failed job is shown once, in the job box, and can be dismissed', async () => {
  const h = panel();
  let tree = await open(h, state());
  find(tree, 'Field', 'ReShade version').props.onActivate();
  tree = h.render();
  click(tree, 'Check for a new ReShade now');
  const failed = state({ job: { task: '', error: 'reshade.me answered HTTP 503' } });
  h.respond('check_reshade', { ok: false, error: 'reshade.me answered HTTP 503', state: failed });
  await settle();
  tree = h.render();
  assert.deepEqual(h.toasts, [], 'not twice: the box shows it');
  assert.ok(findText(tree, 'HTTP 503'));
  click(tree, 'Dismiss');
  assert.equal(findText(h.render(), 'HTTP 503'), undefined);
});

test('no backend: the panel says so instead of spinning forever, can try again and still update', async () => {
  const h = panel();
  assert.ok(find(h.render(), 'Spinner'), 'a spinner while the first state loads');
  h.fail('get_state', new Error('plugin not loaded'));
  await settle();
  let tree = h.render();
  assert.ok(findText(tree, 'plugin not loaded'));
  assert.ok(find(tree, 'Field', 'DeckyReshade unavailable'));
  assert.ok(button(tree, 'Check for updates'), 'Updates stays reachable');
  assert.ok(find(tree, 'Field', 'Installed version 0.0.0-test'), 'the version from the build');
  click(tree, 'Try again');
  assert.ok(find(h.render(), 'Spinner'));
  h.respond('get_state', ok(state()));
  await settle();
  assert.deepEqual(labels(h.render(), 'Field'), ['Games', 'Shaders', 'ReShade version', 'Troubleshooting', 'About']);
});

test('shaders: the package list loads once, after a running job', async () => {
  const h = panel();
  let tree = await open(h, state({ job: { task: 'Updating shaders…', error: '' } }));
  find(tree, 'Field', 'Shaders').props.onActivate();
  h.render();
  assert.equal(h.calls.filter(c => c.name === 'load_packages').length, 0, 'waits for the job');
  h.advance(700);  // the panel polls while a job runs
  h.respond('get_state', ok(state()));
  await settle();
  h.render(); h.render();
  assert.equal(h.calls.filter(c => c.name === 'load_packages').length, 1);
  h.respond('load_packages', ok(state({ shaders: { installed: ['standard-effects'], packages: [
    { id: 'standard-effects', name: 'Standard effects', description: '', default: true, required: false }] } })));
  await settle();
  assert.ok(find(h.render(), 'ToggleField', 'Standard effects').props.checked);
  h.render();
  assert.equal(h.calls.filter(c => c.name === 'load_packages').length, 1, 'once');
});

test('shaders: a failed package list says why and offers Try again, with a spinner only while it loads', async () => {
  const h = panel();
  let tree = await open(h, state());
  find(tree, 'Field', 'Shaders').props.onActivate();
  h.render();
  assert.ok(find(h.render(), 'Spinner'), 'the first load');
  const error = 'github.com could not be reached';
  h.respond('load_packages', { ok: false, error, state: state({ job: { task: '', error } }) });
  await settle();
  tree = h.render();
  assert.equal(find(tree, 'Spinner'), undefined, 'nothing is loading');
  assert.ok(findText(find(tree, 'Field', 'Shader packages unavailable').props.description, error));
  h.render();
  assert.equal(h.calls.filter(c => c.name === 'load_packages').length, 1, 'not again by itself');
  click(tree, 'Try again');
  h.render();
  tree = h.render();
  assert.ok(find(tree, 'Spinner'), 'loading again');
  assert.equal(button(tree, 'Try again'), undefined);
  assert.equal(h.calls.filter(c => c.name === 'load_packages').length, 2);
  h.respond('load_packages', ok(state({ shaders: { installed: ['standard-effects'], packages: [
    { id: 'standard-effects', name: 'Standard effects', description: '', default: true, required: false }] } })));
  await settle();
  tree = h.render();
  assert.ok(find(tree, 'ToggleField', 'Standard effects'));
  assert.equal(find(tree, 'Field', 'Shader packages unavailable'), undefined);
});

test('with launch options: turning a game on copies its line once, and the page can copy it again', async () => {
  const h = panel();
  h.running = { appid: 80 };
  const manual = state({ settings: { ...state().settings, use_launch_options: true } });
  let tree = await open(h, manual);
  find(tree, 'Field', 'This game: Hades').props.onActivate();
  h.render();
  h.respond('get_game', gameInfo({ enabled: false, renodx: { installed: '', auto: '', mod: null } }));
  await settle();
  tree = h.render();
  const line = manual.launch_options.dxgi;
  assert.ok(findText(tree, line), 'the line is on the page');
  find(tree, 'ToggleField', 'ReShade in this game').props.onChange(true);
  await settle();
  h.respond('enable_game', { ok: true });
  await settle();
  assert.deepEqual(h.copied, [line]);
  assert.match(h.toasts.at(-1).body, /^Launch options copied/);
  h.respond('get_game', gameInfo({ renodx: { installed: '', auto: '', mod: null } }));
  await settle();
  find(h.render(), 'ToggleField', 'AutoHDR').props.onChange(true);  // same API: nothing new to paste
  await settle();
  h.respond('enable_game', { ok: true });
  await settle();
  assert.equal(h.copied.length, 1);
  h.respond('get_game', gameInfo({ autohdr: true, renodx: { installed: '', auto: '', mod: null } }));
  await settle();
  click(h.render(), 'Copy launch options');
  await settle();
  assert.deepEqual([h.copied.length, h.applied], [2, []]);
});

test('About is the last row; its page has the plugin info first and Updates last', async () => {
  const h = panel();
  let tree = await open(h, state());
  assert.equal(labels(tree, 'Field').at(-1), 'About');
  assert.equal(find(tree, 'Field', 'About').props.description, 'Version 0.1.0 · updates');
  find(tree, 'Field', 'About').props.onActivate();
  tree = h.render();
  const sections = all(tree).filter(n => n.type === 'PanelSection').map(n => n.props.title);
  assert.deepEqual(sections, ['About', 'DeckyReshade', "Rayek's store", 'Updates']);
  assert.ok(find(tree, 'Field', 'Version 0.1.0'));
  assert.ok(find(tree, 'Field', 'Downloaded on your device'));
});

test('plugin updates: no published release is not "up to date"; a newer one can be downloaded', async () => {
  const h = panel();
  let tree = await open(h, state());
  h.respond('check_for_updates', { ok: false });  // the main page's own check
  await settle();
  find(tree, 'Field', 'About').props.onActivate();
  click(h.render(), 'Check for updates');
  h.respond('check_for_updates', { ok: true, current_version: '0.1.0', update_available: false, download_available: false,
    no_release: true, message: 'No release has been published yet (or the repository is private).' });
  await settle();
  tree = h.render();
  assert.ok(find(tree, 'Field', 'No public release yet'));
  assert.equal(find(tree, 'Field', 'Up to date'), undefined);
  click(tree, 'Check for updates');
  h.respond('check_for_updates', { ok: true, current_version: '0.1.0', latest_version: '0.2.0', update_available: true,
    download_available: true, asset_name: 'DeckyReshade-0.2.0.zip' });
  await settle();
  click(h.render(), 'Update to 0.2.0');
  assert.deepEqual(h.calls.find(c => c.name === 'perform_update').args, ['0.2.0', 'stable']);
  h.respond('perform_update', { ok: true, path: '/home/deck/Downloads/DeckyReshade-0.2.0.zip', sha256: 'ab', plugin: 'X', version: '0.2.0' });
  await settle();
  tree = h.render();
  assert.ok(find(tree, 'Field', '0.2.0 downloaded'));
  assert.ok(findText(tree, '~/Downloads/DeckyReshade-0.2.0.zip'), 'the path inside home as ~/');
});

test('the update channel chosen in About goes with every check and download', async () => {
  const h = panel();
  const newer = latest_version => ({ ok: true, current_version: '0.1.0', latest_version, update_available: true, download_available: true });
  const args = name => h.calls.filter(c => c.name === name).map(c => c.args);
  const tree = await open(h, state());
  h.respond('check_for_updates', newer('0.2.0'));
  await settle();
  find(tree, 'Field', 'About').props.onActivate();
  click(h.render(), 'Update to 0.2.0');
  h.respond('perform_update', { ok: false, error: 'The disk is full.' });
  await settle();
  find(h.render(), 'DropdownItem', 'Update channel').props.onChange({ data: 'beta' });
  h.respond('check_for_updates', newer('0.3.0-pre.1'));
  await settle();
  click(h.render(), 'Update to 0.3.0-pre.1');
  assert.deepEqual(args('check_for_updates'), [['stable'], ['beta']]);
  assert.deepEqual(args('perform_update'), [['0.2.0', 'stable'], ['0.3.0-pre.1', 'beta']]);
});

test('B and the back button go back one page, and the row that opened the page takes the focus again', async () => {
  const h = panel({}, { keep: ['SectionLink'] });
  let tree = await open(h, state());
  const row = title => all(tree).find(n => n.type?.name === 'SectionLink' && n.props.title === title);
  row('Games').props.onOpen();
  tree = h.render();
  row('Hades').props.onOpen();
  tree = h.render();
  const shell = all(tree).find(n => n.type === 'Focusable' && n.props.onCancelButton);
  let stopped = 0;
  shell.props.onCancelButton({ preventDefault() {}, stopPropagation() { stopped++; } });
  assert.equal(stopped, 1, 'B does not close the menu');
  tree = h.render();
  assert.equal(row('Hades').props.focus, true, 'back on Games, on the game');
  assert.equal(row('God of War').props.focus, false);
  click(tree, '‹ ReShade');
  tree = h.render();
  assert.equal(row('Games').props.focus, true, 'back on the main page, on Games');
  tree = await open(h, state());
  assert.equal(row('Games').props.focus, false, 'reopening the menu moves no focus');
});

test('Remove downloaded files asks first, as a destructive action, and reports the outcome', async () => {
  const h = panel();
  let tree = await open(h, state({ enabled: [] }));
  find(tree, 'Field', 'Troubleshooting').props.onActivate();
  click(h.render(), 'Remove downloaded files');
  assert.equal(h.modals.length, 1);
  const dialog = h.modals[0].props;
  assert.equal(dialog.strTitle, 'Remove downloaded files?');
  assert.equal(dialog.strOKButtonText, 'Remove');
  assert.equal(dialog.strCancelButtonText, 'Cancel');
  assert.equal(dialog.bDestructiveWarning, true);
  assert.equal(h.calls.filter(c => c.name === 'remove_data').length, 0, 'nothing before OK');
  dialog.onOK();
  await settle();
  h.respond('remove_data', ok(state({ enabled: [], reshade: { ...state().reshade, installed: null } })));
  await settle();
  assert.deepEqual(h.toasts.map(t => t.title), ['DeckyReshade']);
  assert.match(h.toasts[0].body, /removed/);
  assert.ok(button(h.render(), 'Start setup'), 'the setup wizard again');
});

test('a newer ReShade without known checksums is announced, never offered', async () => {
  const h = panel();
  const newer = state({ reshade: { ...state().reshade, latest: '6.9.0', newer_than_known: '6.9.0' } });
  let tree = await open(h, newer);
  find(tree, 'Field', 'ReShade version').props.onActivate();
  tree = h.render();
  const notice = findText(tree, ' is out. It comes with the next DeckyReshade update');
  assert.ok(notice && notice.props.children.includes('6.9.0'));
  assert.equal(button(tree, 'Update to ReShade 6.9.0'), undefined);
  const update = state({ reshade: { ...state().reshade, installed: '6.7.3', update_available: true } });
  tree = await open(h, update);
  find(tree, 'Field', 'ReShade version').props.onActivate();
  assert.ok(button(h.render(), 'Update to ReShade 6.8.0'), 'the newest version with known checksums');
});

test('turning ReShade off in all games asks first, goes on past a refusal and says how many are done', async () => {
  const h = panel();
  const hades = { ...state().enabled[0], appid: 80, name: 'Hades', renodx: '' };
  let tree = await open(h, state({ enabled: [state().enabled[0], hades] }));
  find(tree, 'Field', 'Games').props.onActivate();
  click(h.render(), 'Turn off ReShade in all games');
  const dialog = h.modals[0].props;
  assert.equal(dialog.strTitle, 'Turn off ReShade in 2 games?');
  assert.match(dialog.strDescription, /AutoHDR and RenoDX mod choices are forgotten.*presets stay/);
  assert.equal(dialog.strOKButtonText, 'Turn off');
  assert.equal(h.calls.filter(c => c.name === 'disable_game').length, 0, 'nothing before the answer');
  h.unmount();  // Decky unmounts the panel while Steam shows the dialog
  dialog.onOK();
  assert.equal(h.calls.filter(c => c.name === 'disable_game').length, 1, 'does not wait for the panel');
  h.remount();
  h.respond('get_state', ok(state({ enabled: [state().enabled[0], hades] })));
  await settle();
  assert.ok(button(h.render(), 'Turn off ReShade in all games').props.disabled, 'on the same page, not twice');
  h.respond('disable_game', { ok: false, error: 'close the game first' });
  await settle();
  h.respond('disable_game', { ok: true, kept: [] });
  await settle();
  assert.deepEqual(h.calls.filter(c => c.name === 'disable_game').map(c => c.args), [[70], [80]]);
  assert.ok(h.toasts.some(t => /close the game first/.test(t.body)), 'the refusal');
  assert.match(h.toasts.at(-1).body, /^1 of 2 games /);
  h.respond('get_state', ok(state({ enabled: [hades] })));
  await settle();
  tree = h.render();
  assert.ok(findText(find(tree, 'Field', 'God of War').props.description, 'ReShade off'), 'the list is up to date');
  assert.ok(findText(tree, 'God of War: close the game first'), 'the refusal names its game on another page');
  assert.ok(!button(tree, 'Turn off ReShade in all games').props.disabled, 'done');
});

test('a change that still runs when the menu is opened again is waited for, and its end is shown', async () => {
  const off = { enabled: false, api: null, renodx: { installed: '', auto: '', mod: null } };
  for (const why of ['', 'Close the game first.']) {
    const h = panel();
    h.running = { appid: 80 };
    const page = async (tree, info) => {
      find(tree, 'Field', 'This game: Hades').props.onActivate();
      h.render();
      h.respond('get_game', gameInfo(info));
      await settle();
      return h.render();
    };
    const toggle = tree => find(tree, 'ToggleField', 'ReShade in this game').props;
    let tree = await page(await open(h, state()), off);
    toggle(tree).onChange(true);
    await settle();
    h.unmount();  // the user closes the menu
    tree = await page(await open(h, state()), off);
    assert.ok(toggle(tree).disabled, 'not twice');
    const now = gameInfo(why ? off : { ...off, enabled: true, api: 'dxgi' });
    h.respond('enable_game', why ? { ok: false, error: why } : { ok: true });
    await settle();
    h.respond('get_game', now);  // asked by the closed page
    h.respond('get_state', ok(state()));
    await settle();
    h.respond('get_state', ok(state()));  // and this
    h.render();
    h.respond('get_game', now);  // the open one loads again
    await settle();
    tree = h.render();
    assert.deepEqual([toggle(tree).checked, !!toggle(tree).disabled], [!why, false]);
    assert.equal(find(tree, 'Field', 'Could not complete')?.props.description.props.children, why || undefined,
      'the reason is on the page, without the name of its game');
    // the next opening waits for nothing
    tree = await page(await open(h, state()), off);
    assert.ok(!toggle(tree).disabled);
  }
});

test('a long RenoDX download started before the menu was opened again holds only its own game, which can be turned off', async () => {
  const h = panel();
  const s = state();
  const page = async (tree, name, info) => {
    find(tree, 'Field', name).props.onActivate();
    h.render();
    h.respond('get_game', gameInfo(info));
    await settle();
    return h.render();
  };
  const toggle = (tree, label = 'ReShade in this game') => find(tree, 'ToggleField', label).props;
  const reason = tree => find(tree, 'Field', 'The last change is not finished yet');
  const games = tree => { find(tree, 'Field', 'Games').props.onActivate(); return h.render(); };
  const noMod = { renodx: { installed: '', auto: mod.name, mod } };
  let tree = await page(games(await open(h, s)), 'God of War', noMod);
  toggle(tree, 'Use the RenoDX mod').onChange(true);
  assert.equal(reason(h.render()), undefined, 'the panel it was made in has its controls disabled only for the call');
  await settle();
  h.unmount();  // the user closes the menu during the download

  tree = games(await open(h, s));
  assert.ok(!button(tree, 'Turn off ReShade in all games').props.disabled);
  tree = await page(tree, 'Hades', { enabled: false, api: null, ...noMod });
  assert.ok(!toggle(tree).disabled, 'another game can be changed');
  assert.equal(reason(tree), undefined);
  for (const [name, label] of [['ReShade version', 'Add-on build'], ['ReShade version', 'Use launch options']]) {
    tree = await open(h, s);
    find(tree, 'Field', name).props.onActivate();
    assert.ok(!toggle(h.render(), label).disabled, label);
  }

  tree = await page(games(await open(h, s)), 'God of War', noMod);
  assert.match(reason(tree).props.description, /RenoDX mod can take a few minutes.*can still turn ReShade off/);
  assert.ok(toggle(tree, 'Use the RenoDX mod').disabled && toggle(tree, 'AutoHDR').disabled, 'no second change over it');
  assert.ok(!toggle(tree).disabled, 'but off');
  toggle(tree).onChange(false);
  await settle();
  h.respond('disable_game', { ok: true, kept: [] });
  await settle();
  const off = gameInfo({ enabled: false, api: null, ...noMod });
  h.respond('get_game', off);
  await settle();
  h.respond('get_state', ok(state({ enabled: [] })));
  await settle();
  tree = h.render();
  assert.ok(reason(tree), 'the download still runs');
  assert.deepEqual([toggle(tree).checked, toggle(tree).disabled], [false, true]);

  // the download ends while another page is open: the refusal is shown there, and the state is read again
  tree = await open(h, state({ enabled: [] }));
  const why = 'ReShade was turned on, off or changed in this game meanwhile.';
  h.respond('enable_game', { ok: false, error: why });
  await settle();
  h.respond('get_state', ok(state({ enabled: [] })));
  await settle();
  assert.ok(findText(h.render(), `God of War: ${why}`), 'with the name, as another page is open');
  h.respond('get_game', off);  // asked by the closed page
  tree = await page(games(h.render()), 'God of War', { enabled: false, api: null, ...noMod });
  assert.equal(reason(tree), undefined);
  assert.ok(!toggle(tree).disabled, 'free again');
});

test('a game set up that is not in the library now has its name, the reason and a way to turn it off', async () => {
  const h = panel();
  const card = { ...state().enabled[0], appid: 90, name: 'On a card' };
  const s = over => state({ enabled: [card], ...over });
  let tree = await open(h, s());
  find(tree, 'Field', 'Games').props.onActivate();
  find(h.render(), 'Field', 'On a card').props.onActivate();
  tree = h.render();
  assert.ok(all(tree).some(n => n.type === 'PanelSection' && n.props.title === 'On a card'));
  assert.match(find(tree, 'Field', 'Not in the library now').props.description, /SD card or drive is out, or the game was removed/);
  click(tree, 'Turn off ReShade');
  assert.ok(button(h.render(), 'Turn off ReShade').props.disabled, 'not twice');
  await settle();
  h.respond('disable_game', { ok: false, error: "the game's folder is not available" });
  await settle();
  h.respond('get_state', ok(s()));
  await settle();
  tree = h.render();
  assert.ok(find(tree, 'Field', 'Could not complete'), 'the reason, on the page');
  click(tree, 'Turn off ReShade');
  await settle();
  h.respond('disable_game', { ok: true, kept: [] });
  await settle();
  h.respond('get_state', ok(s({ enabled: [] })));
  await settle();
  tree = h.render();
  assert.deepEqual(h.calls.filter(c => c.name === 'disable_game').map(c => c.args), [[90], [90]]);
  assert.equal(button(tree, 'Turn off ReShade'), undefined);
  assert.ok(find(tree, 'Field', 'Game not found'));
  // before the first scan ends, nothing says that the game is gone
  tree = await open(h, s({ scanned: false }));
  find(tree, 'Field', 'Games').props.onActivate();
  find(h.render(), 'Field', 'On a card').props.onActivate();
  tree = h.render();
  assert.equal(find(tree, 'Field', 'Not in the library now'), undefined);
  assert.ok(find(tree, 'Field', 'Scanning your library…'));
  assert.ok(button(tree, 'Turn off ReShade'));
});

test('a log or report that fails says so, a saved report says where it is', async () => {
  const h = panel();
  let tree = await open(h, state());
  find(tree, 'Field', 'Troubleshooting').props.onActivate();
  tree = h.render();
  click(tree, 'Show plugin log');
  h.fail('get_logs', new Error('backend gone'));
  await settle();
  click(tree, 'Save report to Downloads');
  h.respond('save_report', { ok: false, error: 'The report could not be saved (No space left on device).' });
  await settle();
  assert.deepEqual(h.toasts.map(t => t.body), ['backend gone', 'The report could not be saved (No space left on device).']);
  assert.equal(h.modals.length, 0);
  click(tree, 'Save report to Downloads');
  h.respond('save_report', { ok: true, path: '/home/deck/Downloads/DeckyReshade-report-1.txt' });
  await settle();
  assert.equal(h.modals.length, 1);
  assert.equal(h.toasts.length, 2);
});

test('shader packages and build settings send what was switched; a required package stays', async () => {
  const h = panel();
  const pack = (id, required) => ({ id, name: id, description: '', default: false, required });
  const s = state({ shaders: { installed: ['base'], packages: [pack('base', true), pack('extra', false)] } });
  let tree = await open(h, s);
  find(tree, 'Field', 'Shaders').props.onActivate();
  tree = h.render();
  assert.ok(find(tree, 'ToggleField', 'base').props.disabled);
  find(tree, 'ToggleField', 'extra').props.onChange(true);
  assert.ok(find(h.render(), 'ToggleField', 'extra').props.disabled, 'not while the call is out');
  assert.deepEqual(h.respond('set_package', ok(s)).args, ['extra', true]);
  await settle();
  click(h.render(), '‹ ReShade');
  find(h.render(), 'Field', 'ReShade version').props.onActivate();
  assert.match(find(h.render(), 'ToggleField', 'Add-on build').props.description, /^For every game\..*do not work in any game/);
  find(h.render(), 'ToggleField', 'Add-on build').props.onChange(false);
  assert.deepEqual(h.respond('set_setting', ok(s)).args, ['addon', false]);
  await settle();
  find(h.render(), 'ToggleField', 'Use launch options').props.onChange(true);
  assert.deepEqual(h.respond('set_setting', ok(s)).args, ['use_launch_options', true]);
});

test('Use launch options says what still changes outside the game folder', async () => {
  const h = panel();
  const tree = await open(h, state({ settings: { ...state().settings, use_launch_options: true } }));
  find(tree, 'Field', 'ReShade version').props.onActivate();
  assert.match(find(h.render(), 'ToggleField', 'Use launch options').props.description, /outside the game folder only Engine\.ini is changed/);
});

test('a required shader package that is missing can be installed, and then stays', async () => {
  const h = panel();
  const packages = [{ id: 'base', name: 'base', description: '', default: true, required: true }];
  let tree = await open(h, state({ shaders: { installed: [], packages } }));
  find(tree, 'Field', 'Shaders').props.onActivate();
  tree = h.render();
  assert.equal(find(tree, 'ToggleField', 'base').props.disabled, false);
  find(tree, 'ToggleField', 'base').props.onChange(true);
  assert.deepEqual(h.respond('set_package', ok(state({ shaders: { installed: ['base'], packages } }))).args, ['base', true]);
  await settle();
  const base = find(h.render(), 'ToggleField', 'base').props;
  assert.deepEqual([base.checked, base.disabled], [true, true]);
});

test('a switch whose change was refused goes back to what is true', async () => {
  const refused = { ok: false, error: 'No.' };
  const pack = { id: 'extra', name: 'extra', description: '', default: false, required: false };
  const s = state({ shaders: { installed: [], packages: [pack] } });
  const off = gameInfo({ enabled: false, api: null, renodx: { installed: '', auto: '', mod } });
  for (const [page, label, call, info] of [['Shaders', 'extra', 'set_package'], ['ReShade version', 'Add-on build', 'set_setting'],
    ['ReShade version', 'Use launch options', 'set_setting'], ['This game: Hades', 'ReShade in this game', 'enable_game', off],
    ['This game: Hades', 'AutoHDR', 'enable_game', off], ['This game: Hades', 'Use the RenoDX mod', 'enable_game', off],
    ['This game: Hades', 'ReShade in this game', 'disable_game', gameInfo()]]) {
    const h = panel();
    h.running = { appid: 80 };
    find(await open(h, s), 'Field', page).props.onActivate();
    h.render();
    const answer = async () => { if (info) { h.respond('get_game', info); await settle(); } };
    await answer();
    const shown = () => find(h.render(), 'ToggleField', label).props;
    const was = shown().checked;
    shown().onChange(!was);
    assert.equal(shown().checked, !was, `${label}: moves at once`);
    await settle();
    h.respond(call, refused); await settle();
    await answer();
    h.render(); await settle();
    assert.equal(shown().checked, was, label);
  }
});

test('a cancelled question and a closed log, which unmount the panel, leave the page open', async () => {
  const h = panel(), s = state({ enabled: [] });
  find(await open(h, s), 'Field', 'Troubleshooting').props.onActivate();
  const back = async () => { h.unmount(); h.remount(); h.respond('get_state', ok(s)); await settle(); return h.render(); };
  click(h.render(), 'Remove downloaded files');
  assert.ok(button(await back(), 'Remove downloaded files'));
  h.modals[0].props.onCancel();
  click(h.render(), 'Show plugin log');
  h.respond('get_logs', { ok: true, plugin: 'log' }); await settle();
  assert.equal(find(h.modals[1], 'ConfirmModal').props.strTitle, 'DeckyReshade log');
  assert.ok(button(await back(), 'Remove downloaded files'));
  h.advance(5000);
  assert.ok(!button(await open(h, s), 'Remove downloaded files'), 'opened by the user: the main page');
});

test('after a menu the focus is on its dropdown again, but not on the next game\'s when that game was left', async () => {
  for (const leave of [false, true]) {
    const focused = [];
    const node = (type, props) => {
      const focus = () => focused.push(find(props.children, 'DropdownItem')?.props.label);
      return { focus, querySelector: () => ({ focus }) };
    };
    const h = panel({}, { node }), s = state();
    h.running = { appid: 80 };
    find(await open(h, s), 'Field', 'This game: Hades').props.onActivate();
    h.render();
    h.respond('get_game', gameInfo()); await settle();
    find(h.render(), 'DropdownItem', 'Graphics API').props.onMenuWillOpen(() => {});
    h.remount();
    h.respond('get_state', ok(s)); await settle();
    h.render();
    if (leave) {
      click(h.render(), '‹ ReShade');
      find(h.render(), 'Field', 'Games').props.onActivate();
      find(h.render(), 'Field', 'God of War').props.onActivate();
      h.render();
      h.respond('get_game', gameInfo());  // the game that was left
    }
    h.respond('get_game', gameInfo()); await settle();
    assert.ok(find(h.render(), 'DropdownItem', 'Graphics API'));
    assert.deepEqual(focused.filter(Boolean), leave ? [] : ['Graphics API']);
  }
});

test('choosing the update channel, whose menu unmounts the panel, leaves About open', async () => {
  const h = panel();
  find(await open(h, state()), 'Field', 'About').props.onActivate();
  find(h.render(), 'DropdownItem', 'Update channel').props.onMenuWillOpen(() => {});
  h.render();
  assert.ok(find(h.remount(), 'DropdownItem', 'Update channel'));
});
