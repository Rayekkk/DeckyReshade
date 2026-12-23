// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

// One game: ReShade on or off, AutoHDR, a RenoDX mod, the executable and graphics API, ReShade's log.
import { DropdownItem, Field, Navigation, PanelSection, PanelSectionRow, Spinner, ToggleField } from "@decky/ui";
import { FC, ReactNode, useCallback, useEffect, useRef, useState } from "react";
import {
  API_LABEL, APIS, DXGI_APIS, GameInfo, getGame, getLogs, getRenodxMods, LogSummary, RENODX_STATUS, RenodxMod, renodxBadge,
  State,
} from "./api";
import { settle } from "@rayek/deckykit/frontend/result";
import {
  ago, applyGame, Choice, copyLaunchOptions, errorStyle, keepPage, muted, NAME, okText, panel, pick, showText, warnText,
} from "./shared";
import { ActionButton, colors, notify, statusPlaceholder } from "@rayek/deckykit/frontend/ui";

const ANTICHEAT_WARNING = "Anti-cheat detected: ReShade in online games can get you kicked or banned. " +
  "Turning it on is at your own risk.";

const LastRun: FC<{ log?: LogSummary; enabled: boolean }> = ({ log, enabled }) => {
  if (!log?.found)
    return enabled ? <div style={muted}>ReShade has not started in this game yet. Restart the game after turning it on.</div> : null;
  return (
    <div style={muted}>
      <div style={log.errors.length ? warnText : okText}>
        Last start {ago(log.modified)}{log.version ? `, ReShade ${log.version}` : ""}:{" "}
        {log.errors.length ? `${log.errors.length} error${log.errors.length === 1 ? "" : "s"}` : "no errors"}
        {log.warnings ? `, ${log.warnings} warning${log.warnings === 1 ? "" : "s"}` : ""}
      </div>
      {log.errors.slice(-2).map((e, i) => <div key={i}>{e}</div>)}
    </div>
  );
};

// What the AutoHDR add-on did in the game's last start (ReShade.log).
const AUTOHDR_RESULT: Record<string, ReactNode> = {
  on: <div style={okText}>The last start was in HDR.</div>,
  off: <div style={warnText}>The last start stayed in SDR: the AutoHDR add-on does not work with every game.</div>,
  no_hdr: <div style={warnText}>The last start stayed in SDR: HDR is off in Steam's display settings, or this screen has no HDR.</div>,
};

// Steam's own HDR switch (Settings → Display); undefined when this Steam does not say.
const steamHdr = () => (window as unknown as { settingsStore?: { m_ClientSettings?: { gamescope_hdr_enabled?: boolean } } })
  .settingsStore?.m_ClientSettings?.gamescope_hdr_enabled;

// What the RenoDX list says about this game (settings for the RenoDX menu, steps, why it does not work), framed in the
// colour of its status: green working, yellow still being tested, red anything else (broken, abandoned, superseded).
const NOTE_COLORS = { working: [colors.ok, colors.okSurface], wip: [colors.warning, colors.warningSurface] } as const;
const ModNote: FC<{ mod: RenodxMod }> = ({ mod }) => {
  const [line, surface] = NOTE_COLORS[mod.status as keyof typeof NOTE_COLORS] ?? [colors.error, colors.errorSurface];
  return (
    <div style={{ border: `1px solid ${line}`, borderRadius: "4px", padding: "6px 8px", marginTop: "6px", background: surface,
      color: colors.text, fontSize: "12px", overflowWrap: "anywhere" }}>
      {mod.note}
    </div>
  );
};

// The installable RenoDX mods, for picking one by hand; loaded again when the list is fetched again (`at`).
let renodxMods: { at: number; mods: { name: string; status: string }[] } | null = null;

// `waiting`: a change of this game made before the menu was opened again still runs; until its end ReShade can only be
// turned off here. `fail` shows a refused change at the top of the page until the next action (UI.md §5).
export const GamePage: FC<{ game: State["games"][number]; state: State; working: boolean; waiting: boolean;
  setBusy: (b: boolean) => void; refresh: () => void; fail: (why: string) => void }> =
  ({ game, state, working, waiting, setBusy, refresh, fail }) => {
    // what the user chose here, kept while a dropdown menu outside the QAM has the panel unmounted (shared.tsx)
    const draft = (panel.drafts[game.appid] ??= {});
    const [info, setInfo] = useState<GameInfo | null>(null);
    const [api, setApiRaw] = useState<string | null>(draft.api ?? null); // null: the detected one
    const setApi = (a: string | null) => { draft.api = a; setApiRaw(a); };
    const [renodx, setRenodx] = useState(""); // the mod chosen for this game, by name
    const [mods, setMods] = useState(renodxMods?.mods ?? null);
    const [loading, setLoading] = useState(false);
    const [picks, setPicks] = useState(0);
    const choose = useRef<((c: Choice) => void) | null>(null);

    const wanted = useRef(0); // the newest load; an older one finishing late is dropped
    // keepApi: the page comes back after a remount, or ReShade was turned off here, with the API picked before it
    const load = useCallback(async (exe = "", renodxName = "", keepApi = false) => {
      const ticket = ++wanted.current;
      Object.assign(draft, { exe, renodx: renodxName });
      setLoading(true);
      const next = await settle(getGame(game.appid, exe, renodxName));
      if (wanted.current !== ticket) return;
      setInfo(next);
      if (next.ok) {
        setApi(next.enabled ? next.api ?? null : keepApi ? draft.api ?? null : null);
        // the mod shown: the one asked for, or the matched one when that has left the list
        setRenodx(next.renodx?.installed || next.renodx?.mod?.name || "");
      }
      setLoading(false);
    }, [game.appid]);

    useEffect(() => { load(draft.exe ?? "", draft.renodx ?? "", true); }, [load, waiting]);
    useEffect(() => {
      const listener = () => setPicks(n => n + 1);
      panel.onPick = listener;
      return () => { if (panel.onPick === listener) panel.onPick = null; };
    }, []);
    // a dropdown choice, also one made while this page was unmounted, once the game is loaded
    useEffect(() => {
      const chosen = panel.pick;
      if (!info?.ok || loading || chosen?.appid !== game.appid || !choose.current) return;
      panel.pick = null;
      choose.current(chosen.choice);
    }, [info, loading, picks]);
    useEffect(() => {
      const at = state.renodx.fetched_at;
      if (state.renodx.count && renodxMods?.at !== at)
        settle(getRenodxMods()).then(r => { if (r.mods) { renodxMods = { at, mods: r.mods }; setMods(r.mods); } });
    }, [state.renodx.count, state.renodx.fetched_at]);

    // A spinner while loading; a failed read says why and offers Try again, a game that cannot be supported only
    // says why (UI.md §4).
    if (info?.unsupported) return <PanelSection>
      <PanelSectionRow><Field focusable label="Game not supported" description={info.error} /></PanelSectionRow>
    </PanelSection>;
    if (!info?.ok) return statusPlaceholder({ label: "Game details unavailable",
      error: loading || !info ? "" : info.error ?? "Failed", onRetry: () => void load() });

    const detected = info.detected_api ?? "dxgi";
    const effective = api ?? detected;
    const supported = (APIS as readonly string[]).includes(effective);
    const addon = state.reshade.addon;
    const autohdrPossible = addon && DXGI_APIS.includes(effective);
    const renodxOn = !!info.renodx?.installed;
    const mod = info.renodx?.mod ?? null;
    const other = info.others?.find(o => o.api === effective);
    const modFits = !!mod && mod.files.includes(String(info.bits));

    // Apply a change; when ReShade is already on, the game is set up again with the new choice.
    const apply = async (on: boolean, change: { exe?: string; api?: string; autohdr?: boolean; renodx?: string;
      replace?: boolean } = {}) => {
      const exe = change.exe ?? info.exe ?? "";
      const chosen = change.api ?? effective;
      const hdr = (change.autohdr ?? !!info.autohdr) && addon && DXGI_APIS.includes(chosen);
      // the standard build cannot run RenoDX: a change made without the add-on build takes it out
      const reno = addon ? change.renodx ?? info.renodx?.installed ?? "" : "";
      setBusy(true);
      fail("");
      const why = await applyGame(game.appid, game.name, on, exe, chosen, hdr, reno, change.replace);
      fail(why);
      // the line to paste changes only with the API: copied when it is new to this game
      if (!why && on && state.settings.use_launch_options && (!info.enabled || info.api !== chosen))
        await copyLaunchOptions(game.name, chosen);
      if (!why && !on && effective === detected) setApi(null); // found by itself: "Auto" again
      // the mod picked stays; the API too when refused or turned off, so the next try or turn on uses the same
      await load(exe, change.renodx || renodx, !!why || !on);
      setBusy(false);
      refresh();
    };

    choose.current = c => {
      // ReShade off: only the page changes, keeping an API picked by hand
      if (c.exe !== undefined) return void (info.enabled ? apply(true, { exe: c.exe }) : load(c.exe, renodx, true));
      if (c.renodx !== undefined)
        return void (renodxOn ? apply(true, { renodx: c.renodx }) : load(info.exe ?? "", c.renodx, true));
      setApi(c.api ?? null);
      const next = c.api ?? detected;
      if (info.enabled && (APIS as readonly string[]).includes(next)) apply(true, { api: next });
    };

    const showLog = async () => {
      const l = await settle(getLogs(game.appid, info.exe ?? ""));
      if (l.ok) showText(`ReShade log · ${game.name}`, l.reshade ?? "");
      else notify(NAME, l.error ?? "The log could not be read.");
    };

    const row = (child: ReactNode) => <PanelSectionRow>{child}</PanelSectionRow>;
    const busyHere = working || loading || waiting;
    return (
      <>
        <PanelSection title="ReShade">
          {waiting && row(
            <Field label="The last change is not finished yet" description={"A RenoDX mod can take a few minutes to download."
              + (info.enabled ? " You can still turn ReShade off." : "")}>
              <Spinner style={{ width: "20px" }} />
            </Field>,
          )}
          {row(
            <ToggleField label="ReShade in this game" checked={!!info.enabled}
              disabled={working || loading || (!info.enabled && (waiting || !supported))}
              description={!info.enabled && !supported
                ? "This game uses Vulkan, which is not supported. If it has a DirectX mode, pick that under Graphics API below."
                : <LastRun log={info.log} enabled={!!info.enabled} />} onChange={on => apply(on)} />,
          )}
          {other?.reshade && row(
            <ActionButton disabled={busyHere} onClick={() => apply(true, { replace: true })}
              description={<span style={warnText}>
                {`The game's folder has ReShade${other.version && ` ${other.version}`} that DeckyReshade did not put there`
                  + `${info.enabled ? ", so it gets no updates" : ""}. That file is kept and comes back when you turn ReShade off here.`}
              </span>}>
              {`Replace with ReShade ${state.reshade.installed}`}
            </ActionButton>,
          )}
          {other && !other.reshade && row(<div style={{ ...muted, ...warnText }}>
            {`${other.api}.dll in the game's folder was replaced by a file that is not ReShade, and DeckyReshade leaves it alone. `
              + "To get ReShade back, turn it off here, remove that file and turn it on again, then AutoHDR or the RenoDX mod "
              + "if the game used one."}
          </div>)}
          {info.anticheat && row(<div style={errorStyle}>{ANTICHEAT_WARNING}</div>)}
          {supported && (!other || other.reshade) && row(<div style={muted}>
            {(info.enabled ? "In the game, press Home to open ReShade and pick effects there"
              + (info.autohdr ? "." : "; a new game starts with none on.") : "Then restart the game and press Home to open ReShade.")
              + " No keyboard? Map Home to a back button in the game's controller layout."}
          </div>)}
          {state.settings.use_launch_options && supported && row(
            <ActionButton disabled={busyHere} onClick={() => copyLaunchOptions(game.name, effective)}
              description={<span style={{ overflowWrap: "anywhere" }}>Add to the game's launch options: {state.launch_options[effective]}</span>}>
              Copy launch options
            </ActionButton>,
          )}
        </PanelSection>

        <PanelSection title="HDR">
          {steamHdr() === false && row(
            <ActionButton onClick={() => { Navigation.Navigate("/settings/display"); Navigation.CloseSideMenus(); }}
              description={<span style={warnText}>HDR is off in Steam. On a screen with HDR, turn it on for AutoHDR and RenoDX.</span>}>
              Open display settings
            </ActionButton>,
          )}
          {row(
            <ToggleField label="AutoHDR" checked={!!info.autohdr} disabled={busyHere || (!info.autohdr && (!autohdrPossible || renodxOn))}
              description={!addon ? "Needs the add-on build (ReShade version page)."
                : !DXGI_APIS.includes(effective) ? "Works only with DirectX 10/11/12 games."
                : renodxOn ? "Off while the RenoDX mod is on: use one or the other."
                : <>
                  {info.autohdr && info.log?.found && AUTOHDR_RESULT[info.log.autohdr ?? ""]}
                  <div>Turns SDR into HDR on HDR screens.{state.reshade.autohdr_ready ? "" : " Downloads the add-on first (about 150 KB)."}
                    {info.autohdr && " If the game already had its own ReShade preset, turn on the AdvancedAutoHDR effect in ReShade (Home)."}</div>
                </>}
              onChange={on => apply(true, { autohdr: on })} />,
          )}
          {row(
            <Field label="RenoDX mod" description={mod ? <>
              <div style={mod.status === "working" ? okText : mod.status === "wip" ? warnText : errorStyle}>
                {RENODX_STATUS[mod.status] ?? (mod.note ? "Not marked working in the RenoDX list." : "See the mod's page for its status.")}
              </div>
              <div>{mod.name} · by {mod.maintainer}</div>
              {mod.note && <ModNote mod={mod} />}
            </> : state.renodx.count ? "No RenoDX mod in the list matches this game; you can pick one below."
              : "The RenoDX list is not loaded yet (ReShade version page → Refresh RenoDX list)."} />,
          )}
          {row(
            <ToggleField label="Use the RenoDX mod" checked={renodxOn}
              disabled={busyHere || (!renodxOn && (!addon || !!info.autohdr || !info.enabled && !supported || !renodx || (!!mod && !modFits)))}
              description={!addon ? "Needs the add-on build (ReShade version page)."
                : info.autohdr ? "Off while AutoHDR is on: use one or the other."
                : !renodx ? "Pick a mod below."
                : mod && !modFits ? (mod.files.length ? `This mod is only ${mod.files.map(b => `${b}-bit`).join(" and ")}; the executable is ${info.bits}-bit.`
                  : mod.engine ? `Not installable from here: the ${mod.engine} mod needs steps for this game that DeckyReshade cannot take (see the note), or is not marked working yet; install it by hand: ${mod.page}`
                  : `Not installable from here (only on Nexus Mods or Discord, or from an author DeckyReshade does not know yet); install it by hand: ${mod.page}`)
                : mod?.engine_ini ? `Downloads the ${mod.engine} mod from ${mod.host || "its author"}, turns on HDR in the game's Engine.ini (read-only, as the RenoDX list asks) and sets Upgrade Path to Off; turning the mod off puts only Engine.ini back. Start the game once before, so it makes its settings folder.`
                : mod?.engine ? `Downloads the ${mod.engine} mod from ${mod.host || "its author"}: made for the whole engine and tried on this game by its users.${mod.settings ? " Sets Upgrade Path to Off, as the RenoDX list asks." : " A setting the note names goes in the RenoDX menu in ReShade (Home)."}`
                : `Downloads the mod from ${mod?.host || "its author"} and puts it next to ReShade. If the game has its own HDR setting, turn it on there.`}
              onChange={on => apply(on || !!info.enabled, { renodx: on ? renodx : "" })} />,
          )}
          {renodxOn && row(<div style={muted}>
            If the AdvancedAutoHDR effect is on in ReShade (Home), turn it off there: with the mod it would process the picture twice.
          </div>)}
          {renodxOn && row(
            <ActionButton disabled={busyHere} onClick={() => apply(true)} description="Downloads the newest snapshot of the mod again.">
              Update RenoDX mod
            </ActionButton>,
          )}
          {mods && mods.length > 0 && row(
            <DropdownItem layout="below" childrenContainerWidth="max" label="Another RenoDX mod" disabled={busyHere} selectedOption={renodx || null}
              strDefaultLabel="None" description="Only if the matched one is wrong or none was found."
              rgOptions={mods.map(m => ({ data: m.name, label: `${renodxBadge(m.status)} ${m.name}${m.name === info.renodx?.auto ? " (matched)" : ""}` }))}
              onMenuWillOpen={keepPage} onChange={o => pick(game.appid, { renodx: o.data })} />,
          )}
        </PanelSection>

        <PanelSection title="Advanced">
          {row(
            <DropdownItem layout="below" childrenContainerWidth="max" label="Executable" disabled={busyHere} selectedOption={info.exe}
              description={`${info.bits}-bit. ReShade goes into this file's folder; pick the one that runs the game.`}
              rgOptions={(info.candidates ?? []).map(c => ({ data: c.exe, label: `${c.exe} (${c.bits}-bit)${c.running ? ", running now" : ""}` }))}
              onMenuWillOpen={keepPage} onChange={o => pick(game.appid, { exe: o.data })} />,
          )}
          {row(
            <DropdownItem layout="below" childrenContainerWidth="max" label="Graphics API" disabled={busyHere} selectedOption={api ?? "auto"}
              description={info.detected_how === "default" ? "Could not be read from the game; DirectX 10/11/12 is the most common."
                : detected === "vulkan" ? "Vulkan games are not supported. If the game also has a DirectX mode, pick that here."
                : "If ReShade does not appear, try another one; dinput8 works with most games as a last resort."}
              rgOptions={[{ data: "auto", label: `Auto: ${API_LABEL[detected] ?? detected}` }, ...APIS.map(a => ({ data: a, label: API_LABEL[a] }))]}
              onMenuWillOpen={keepPage} onChange={o => pick(game.appid, { api: o.data === "auto" ? null : o.data as string })} />,
          )}
          {row(
            <ActionButton disabled={!info.log?.found} onClick={showLog}>
              Show ReShade log
            </ActionButton>,
          )}
        </PanelSection>
      </>
    );
  };
