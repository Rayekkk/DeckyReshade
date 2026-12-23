// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

// rollup's TypeScript plugin drops tsconfig's files outside src/, so the build finds these globals only from here.
/// <reference path="../node_modules/@rayek/deckykit/frontend/steam.d.ts" />

// The panel: the setup wizard until ReShade is in place, then a main list of pages (UI.md §1 level B), About last.
import { definePlugin, useQuickAccessVisible } from "@decky/api";
import { Field, PanelSection, PanelSectionRow, Spinner, staticClasses } from "@decky/ui";
import { FC, ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { AboutPage, INSTALL_HINT, UpdateController, UpdateSection, UpdateBanner } from "@rayek/deckykit/frontend/about";
import { API_LABEL, checkForUpdates, Enabled, getState, performUpdate, scanGames, sessionEnded, sessionStarted, State } from "./api";
import { GamePage } from "./game";
import { ReshadePage, ShadersPage, TroubleshootingPage } from "./pages";
import { settle } from "@rayek/deckykit/frontend/result";
import { onAppLifetime, runningApp } from "@rayek/deckykit/frontend/steamInternals";
import { applyGame, errorStyle, ICONS, muted, NAME, panel, runLater, startAnew, warnText } from "./shared";
import { ActionButton, confirmAction, infoRow, notify, PageHeader, PageShell, SectionLink, statusPlaceholder, useKeptState } from "@rayek/deckykit/frontend/ui";
import { inWizard, Run, Wizard } from "./wizard";

type Page = "games" | "game" | "shaders" | "reshade" | "troubleshooting" | "about";

// One updater per plugin load: a check or download keeps running while the QAM is closed or the page changes.
let updates: UpdateController | null = null;
const updater = () => (updates ??= new UpdateController({ check: checkForUpdates, download: performUpdate, channels: true }, "deckyreshade"));

const gameSummary = (g?: Enabled) => !g ? "ReShade off"
  : `ReShade on · ${API_LABEL[g.api] ?? g.api}${g.autohdr ? " · AutoHDR" : ""}${g.renodx ? " · RenoDX" : ""}`;
const renodxNote = (status: string | null) =>
  status ? `RenoDX mod: ${status === "working" ? "working" : status === "wip" ? "in progress" : "see its notes"}` : undefined;
const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;

// Every open of the menu starts on the main page (in game: with This game at the top), as in Legion Go 2 Companion;
// back from a dropdown menu or a dialog, which Decky unmounts the panel for, it is on the page it was.
const Content: FC = () => {
  const visible = useQuickAccessVisible();
  const [seen, setSeen] = useKeptState("seen", false);  // true from the start only in a panel that came back
  const [resumed] = useState(() => { if (!seen) startAnew(); return seen; });
  useEffect(() => setSeen(true), []);
  const [state, setStateRaw] = useState<State | null>(panel.lastState);
  const [error, setError] = useState("");
  const [failure, setFailure] = useState("");  // the last refused action, until the next action or page (UI.md §5)
  const [busy, setBusyRaw] = useState(false);
  const busyNow = useRef(false);  // the same, for a listener between two renders
  const setBusy = useCallback((b: boolean) => { busyNow.current = b; setBusyRaw(b); }, []);
  // games whose change still ran when the menu was opened again: only their pages wait for it
  const [waiting, setWaiting] = useState(() => [...panel.applying]);
  const [page, setPageRaw] = useKeptState<Page | null>("page", null);
  const [gameId, setGameId] = useKeptState<number | null>("game", null);
  const [gameFromList, setGameFromList] = useKeptState("from-list", false); // opened from Games (else main)
  const shownGame = useRef<number | null>(null);  // for a listener too
  shownGame.current = page === "game" ? gameId : null;
  const [back, setBack] = useState("");  // the row of the page just left: focused once on the way back
  const openers = useRef<Partial<Record<Page, string>>>({});  // the row that opened each page
  const [, rerender] = useState(0);

  const setState = useCallback((s: State) => { panel.lastState = s; setStateRaw(s); }, []);
  const refresh = useCallback(() => settle(getState()).then(r => {
    if (r.state) { setState(r.state); setError(""); } else setError(r.error ?? "No answer from the backend.");
  }), [setState]);

  // The library is scanned on every open of the menu, so new games and shortcuts show up; not when the panel comes
  // back from a dropdown menu or a dialog, which changes nothing in it.
  const load = useCallback(() => settle(getState()).then(r => {
    if (!r.state) return setError(r.error ?? "No answer from the backend.");
    setState(r.state);
    if (!resumed) settle(scanGames()).then(s => s.state && setState(s.state));
  }), [setState, resumed]);
  useEffect(() => { load(); }, [load]);

  // Poll while a download runs (and while any call is out: a job only shows up in the state it returns at its end).
  useEffect(() => {
    if (!state?.job.task && !busy) return;
    const t = setInterval(refresh, 700);
    return () => clearInterval(t);
  }, [state?.job.task, busy, refresh]);

  // A failed job is shown by the job box; any other refusal there too, and as a toast.
  const run: Run = async call => {
    setBusy(true);
    setFailure("");
    const r = await settle(call());
    if (r.state) setState(r.state);
    if (!r.ok && r.error !== r.state?.job.error) {
      notify(NAME, r.error ?? "Failed");
      setFailure(r.error ?? "Failed");
    }
    setBusy(false);
    return r;
  };
  // how the change of a game ended, also one made before the menu was closed and opened again
  useEffect(() => {
    const stillWaiting = () => setWaiting(games => games.filter(g => panel.applying.includes(g)));
    const listener = async (appid: number, name: string, why: string) => {
      if (why) setFailure(shownGame.current === appid ? why : `${name}: ${why}`);
      if (!busyNow.current) await refresh();  // else the call this panel waits for does it at its end
      stillWaiting();
    };
    panel.onApplied = listener;
    stillWaiting();  // one may have ended since the first render
    return () => { if (panel.onApplied === listener) panel.onApplied = null; };
  }, [refresh]);
  // a choice made in a dropdown menu, which Decky unmounts the panel for: run here, also when made meanwhile
  useEffect(() => {
    const listener = (call: Parameters<Run>[0]) => void run(call);
    panel.onRun = listener;
    const waiting = panel.later;
    panel.later = null;
    if (waiting) listener(waiting);
    return () => { if (panel.onRun === listener) panel.onRun = null; };
  }, []);

  const open = (next: Page, link: string) => {
    openers.current[next] = link;
    setBack("");
    setFailure("");
    setPageRaw(next);
  };
  const goBack = (to: Page | null) => {
    setBack(page ? openers.current[page] ?? "" : "");
    setFailure("");
    setPageRaw(to);
  };
  const openGame = (appid: number, fromList: boolean) => {
    setGameFromList(fromList);
    setGameId(appid);
    open("game", fromList ? `game-${appid}` : "this-game");
  };
  const focus = (id: string) => visible && back === id;

  // The dialog unmounts the panel: the work starts at once, and the panel mounted after it, on the same page, waits for it.
  const turnOffAll = () => {
    const games = state?.enabled ?? [];
    const work = async () => {
      let ok = 0;
      for (const g of games) if (!await applyGame(g.appid, g.name, false)) ok++;
      notify(NAME, `${ok} of ${plural(games.length, "game")} restored to how they were.`);
      return settle(getState());
    };
    confirmAction(`Turn off ReShade in ${plural(games.length, "game")}?`,
      "Each game's graphics API, AutoHDR and RenoDX mod choices are forgotten. Your ReShade settings and presets stay in the game folders.",
      "Turn off", () => { const done = work(); runLater(() => done); }, { destructive: true });
  };

  if (!state) return <>
    {statusPlaceholder({ title: NAME, label: `${NAME} unavailable`, error, onRetry: () => { setError(""); load(); } })}
    {/* A plugin that cannot start can still be updated. */}
    {error && <UpdateSection controller={updater()} version={__PLUGIN_VERSION__} />}
  </>;

  if (inWizard(state)) return <Wizard state={state} busy={busy} run={run} onDone={() => rerender(n => n + 1)} />;

  const { reshade, job, settings } = state;
  const working = busy || !!job.task;
  const enabled = (appid: number) => state.enabled.find(g => g.appid === appid);
  const running = runningApp();
  const runningGame = running ? state.games.find(g => g.appid === running.appid) : undefined;

  // A download in progress, a failed one or a refused action, at the top of every page.
  const shown = failure || (job.error !== panel.dismissedError ? job.error : "");
  const status = (job.task || shown) ? (
    <PanelSection>
      {job.task && <PanelSectionRow><Field label={job.task}><Spinner style={{ width: "20px" }} /></Field></PanelSectionRow>}
      {shown && <>
        {infoRow("Could not complete", <div role="alert" style={errorStyle}>{shown}</div>)}
        <PanelSectionRow>
          <ActionButton onClick={() => { panel.dismissedError = job.error; setFailure(""); rerender(n => n + 1); }}>Dismiss</ActionButton>
        </PanelSectionRow>
      </>}
    </PanelSection>
  ) : null;

  const subpage = (title: string, body: ReactNode) => (
    <PageShell onBack={() => goBack(null)}>
      <PageHeader title={title} back="ReShade" onBack={() => goBack(null)} focus={visible} />
      {status}
      {body}
    </PageShell>
  );

  if (!page) {
    const renodxGames = state.games.filter(g => g.renodx).length;
    const installed = state.shaders.installed.length;
    return (
      <PageShell>
        <UpdateBanner controller={updater()} onOpen={() => open("about", "about")} />
        {status}
        <PanelSection title="ReShade">
          {runningGame && <SectionLink icon={ICONS.game} title={`This game: ${runningGame.name}`} focus={focus("this-game")}
            description={gameSummary(enabled(runningGame.appid))} note={renodxNote(runningGame.renodx)}
            onOpen={() => openGame(runningGame.appid, false)} />}
          <SectionLink icon={ICONS.games} title="Games" focus={focus("games")}
            description={`${state.enabled.length} with ReShade · ${renodxGames} with a RenoDX mod · ${plural(state.games.length, "game")}`}
            onOpen={() => open("games", "games")} />
          <SectionLink icon={ICONS.shaders} title="Shaders" focus={focus("shaders")}
            description={`${plural(installed, "package")} installed`} onOpen={() => open("shaders", "shaders")} />
          <SectionLink icon={ICONS.version} title="ReShade version" focus={focus("reshade")}
            description={`ReShade ${reshade.installed} · ${reshade.addon ? "add-on build" : "standard build"} · ${settings.version === "latest" ? "updates automatically" : "fixed version"}`}
            note={reshade.update_available && <span style={warnText}>ReShade {reshade.known} is available.</span>}
            onOpen={() => open("reshade", "reshade")} />
        </PanelSection>
        <PanelSection title="Plugin">
          <SectionLink icon={ICONS.troubleshooting} title="Troubleshooting" focus={focus("troubleshooting")}
            description="Logs and a report for when ReShade does not work." onOpen={() => open("troubleshooting", "troubleshooting")} />
          <SectionLink icon={ICONS.about} title="About" focus={focus("about")} description={`Version ${state.version} · updates`}
            onOpen={() => open("about", "about")} />
        </PanelSection>
      </PageShell>
    );
  }

  if (page === "game" && gameId !== null) {
    const game = state.games.find(g => g.appid === gameId);
    const gone = enabled(gameId); // used when the library does not have the game
    const up = () => goBack(gameFromList ? "games" : null);
    const turnOff = async () => {
      setBusy(true);
      setFailure("");
      setFailure(await applyGame(gameId, gone?.name ?? "", false));
      await refresh();
      setBusy(false);
    };
    return (
      <PageShell onBack={up}>
        <PageHeader title={game?.name ?? gone?.name ?? "Game"} back={gameFromList ? "Games" : "ReShade"} onBack={up} focus={visible} />
        {status}
        {game ? <GamePage key={game.appid} game={game} state={state} working={working} waiting={waiting.includes(game.appid)}
          setBusy={setBusy} refresh={refresh} fail={setFailure} />
          : <PanelSection>
            {!state.scanned ? infoRow("Scanning your library…", "Its page opens when the game is found.")
              : gone ? infoRow("Not in the library now", "The game's SD card or drive is out, or the game was removed from "
                + "Steam. With the card or drive back in, the game is here again the next time you open this menu.")
              : infoRow("Game not found", "ReShade is off, and this game is not in the library any more.")}
            {gone && <PanelSectionRow>
              <ActionButton disabled={working} onClick={turnOff}
                description="Works while the game's folder can be reached. Your ReShade settings, presets and logs stay in it.">
                Turn off ReShade
              </ActionButton>
            </PanelSectionRow>}
          </PanelSection>}
      </PageShell>
    );
  }

  if (page === "games") {
    const others = state.games.filter(g => !enabled(g.appid))
      .sort((a, b) => (b.appid === runningGame?.appid ? 1 : 0) - (a.appid === runningGame?.appid ? 1 : 0));
    return subpage("Games", <>
      {state.enabled.length > 0 && (
        <PanelSection title="With ReShade">
          {state.enabled.map(g => (
            <SectionLink key={g.appid} icon={ICONS.game} title={g.name} description={gameSummary(g)} note={g.exe}
              focus={focus(`game-${g.appid}`)} onOpen={() => openGame(g.appid, true)} />
          ))}
          <PanelSectionRow>
            <ActionButton disabled={working} onClick={turnOffAll}
              description="Removes ReShade's DLLs and Wine settings from every game; launch options you added yourself stay. Your ReShade settings, presets and logs stay in the game folders. Do this before uninstalling.">
              Turn off ReShade in all games
            </ActionButton>
          </PanelSectionRow>
        </PanelSection>
      )}
      <PanelSection title={state.scanned ? "All games" : "Scanning your library…"}>
        {others.map(g => (
          <SectionLink key={g.appid} icon={ICONS.game} title={`${g.appid === runningGame?.appid ? "▶ " : ""}${g.name}`}
            description={g.nonsteam ? "Non-Steam game" : "ReShade off"} note={renodxNote(g.renodx)}
            focus={focus(`game-${g.appid}`)} onOpen={() => openGame(g.appid, true)} />
        ))}
        {state.scanned && !others.length
          && infoRow("No other games found", <span style={muted}>Games you install show up the next time you open this menu.</span>)}
      </PanelSection>
    </>);
  }

  if (page === "shaders") return subpage("Shaders", <ShadersPage state={state} working={working} run={run} />);
  if (page === "reshade") return subpage("ReShade version", <ReshadePage state={state} working={working} run={run} />);
  if (page === "troubleshooting")
    return subpage("Troubleshooting", <TroubleshootingPage state={state} working={working} run={run} onRemoved={() => goBack(null)} />);
  return (
    <PageShell onBack={() => goBack(null)}>
      <PageHeader title="About" back="ReShade" onBack={() => goBack(null)} focus={visible} />
      <AboutPage name={NAME} version={state.version} license="GPL-3.0-or-later"
        description="ReShade for Steam and non-Steam games under Proton, set up from Gaming Mode."
        notes="Copyright (c) 2026 Rayek. Dependency notices are included in the plugin package."
        credits={[["Downloaded on your device", "ReShade by crosire (reshade.me); AutoHDR add-on by EndlesslyFlowering; " +
          "AdvancedAutoHDR by Pumbo; RenoDX mods by their authors; shaders by theirs."]]}
        updates={updater()} home={state.home} install={`${INSTALL_HINT} Your games stay set up.`} />
    </PageShell>
  );
};

// A shader-like prism.
const ReshadeIcon = () => (
  <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2}
    strokeLinecap="round" strokeLinejoin="round" style={{ width: "1em", height: "1em" }}>
    <path d="M12 3 3 20h18z" />
    <path d="M12 3v17" />
  </svg>
);

export default definePlugin(() => {
  updater().watch();
  // Never fail silently: when a game set up here exits, the backend checks that ReShade actually ran.
  const lifetime = onAppLifetime(NAME, async n => {
    if (n?.bRunning) {
      await settle(sessionStarted(n.unAppID));
      return;
    }
    const res = await settle(sessionEnded(n.unAppID));  // a backend restarting just answers ok: false
    // ReShade ran but AutoHDR left the game in SDR, or ReShade did not start at all
    if (res.warning) notify(res.loaded ? NAME : "ReShade did not start", res.warning);
  });

  return {
    name: "DeckyReshade",
    titleView: <div className={staticClasses.Title}>ReShade</div>,
    content: <Content />,
    icon: <ReshadeIcon />,
    onDismount() {
      lifetime();
      updates?.dispose();
      updates = null;
    },
  };
});
