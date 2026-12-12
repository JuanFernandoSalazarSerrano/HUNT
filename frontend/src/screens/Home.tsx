import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ago, api } from "../api";
import { Err, FixButton, fixFor, useHunt } from "../ui";
import { activeApprovals, useHelm } from "./Helm";
import { pipeLabels, usePipes } from "../pipes";

const PIPE_RE = /FREE: (?:30-automation\/pipelines\/)?([a-z-]+)\.sh (\S+)(?: && (?:30-automation\/pipelines\/)?([a-z-]+)\.sh \S+)?(?: (--map))?/;

/** abc.py writes suggestions for a terminal; turn them into plain sentences + one action each. */
function Move({ s, me, run, go }: { s: string; me: any; run: (p: string, f?: string[]) => void; go: (c: string) => void }) {
  const { setAgentPreset } = useHunt();
  const PIPE_LABEL = pipeLabels(usePipes().data);
  const m = s.match(PIPE_RE);
  const agent = s.match(/^"run (\w+) on ([^"]+)"/);
  if (m) {
    const why = s.match(/\(([^)]+)\)/)?.[1];
    return (
      <div className="row">
        <button className="btn go" onClick={() => run(m[1], m[4] ? [m[4]] : [])}>Run {PIPE_LABEL[m[1]] || m[1]}</button>
        {m[3] && <button className="btn go" onClick={() => run(m[3])}>Run {PIPE_LABEL[m[3]] || m[3]}</button>}
        <span className="soft">Free, no tokens{why ? `. ${why[0].toUpperCase()}${why.slice(1)}` : ""}.</span>
      </div>
    );
  }
  if (agent) {
    const cost = s.match(/\[cost: ([^\]]+)\]/)?.[1];
    const why = s.match(/\) \(([^)]+)\)|" \(([^)]+)\)/);
    return (
      <div className="row">
        <button className="btn pri" onClick={() => go("AGNT")}>Open {agent[1]} agent</button>
        <span className="soft">{agent[2].includes("/") ? agent[2].split("/").pop() : me.target}{why ? `: ${why[1] || why[2]}` : ""}. Uses tokens ({cost}).</span>
      </div>
    );
  }
  if (s.startsWith("👤")) {
    const txt = s.replace(/^👤\s*(you:\s*)?/, "");
    const f = fixFor(txt);                       // program.md or scope: SCOP opens on the exact field or file
    const to = f ? null : txt.includes("00-hitl") ? "HITL" : txt.includes("AGNT") ? "AGNT" : txt.includes("hunt list") ? "HUNT" : null;
    return (
      <div className="row">
        {f && <FixButton f={f} />}
        {to && <button className="btn" onClick={() => { if (to === "AGNT") setAgentPreset({ perms: true }); go(to); }}>{to === "AGNT" ? "Fix in AGNT" : `Open ${to}`}</button>}
        <span className="yellow">{txt[0].toUpperCase() + txt.slice(1)}</span>
      </div>
    );
  }
  return <div className="soft">{s}</div>;
}

export default function Home() {
  const { cur, setCur, go, flash, ask } = useHunt();
  const qc = useQueryClient();
  const s = useQuery({ queryKey: ["sessions"], queryFn: () => api("/api/sessions") });
  const list: any[] = s.data?.sessions || [];
  const me = list.find((x) => x.target === cur);

  const run = async (name: string, flags: string[] = []) => {
    try { const j = await api(`/api/sessions/${cur}/run`, { body: { name, flags, tunables: {} } }); flash(`Started ${j.label}.`); go("RECN"); }
    catch (e: any) { flash(e.message, true); }
  };
  const adopt = async (t: string) => {
    const ok = await ask({ title: `Move ${t} to Hunts?`, body: <p className="prose">The folder moves to {s.data?.hunts_dir}/{t} and <code>50-targets/{t}</code> becomes a symlink to it, so every script keeps working.</p>, ok: "Move folder" });
    if (!ok) return;
    try { await api(`/api/sessions/${t}/adopt`, { method: "POST" }); qc.invalidateQueries({ queryKey: ["sessions"] }); flash(`Moved ${t} to Hunts.`); }
    catch (e: any) { flash(e.message, true); }
  };
  const d = (n: number) => (n ? <span className="delta">+{n}</span> : null);
  const helm = useHelm(cur);
  const PIPE_LABEL = pipeLabels(usePipes().data);
  const helmN = activeApprovals(helm.data);

  return (
    <div className="col">
      <div className="row">
        <h2 style={{ margin: 0 }}>Sessions</h2>
        <span className="muted clip" style={{ flex: 1 }} title={s.data?.hunts_dir}>{s.data?.hunts_dir}</span>
        <button className="btn pri" onClick={() => go("NEW")}>New session</button>
      </div>
      <Err e={s.error} />
      {helmN > 0 && (
        <div className="row">
          <span className="note">{helmN} HELM approval{helmN === 1 ? " is" : "s are"} active{cur ? ` for ${cur}` : ""}. Agents run {helmN === 1 ? "that T2 action" : "those T2 actions"} without asking, until you delete the line.</span>
          <button className="btn sm" onClick={() => go("HELM")}>Open HELM</button>
        </div>
      )}
      {list.length > 0 ? (
        <table className="t board">
          <thead><tr>
            <th>Program</th><th>Status</th><th className="n">Subdomains</th><th className="n">Live</th><th className="n">URLs</th>
            <th className="n">Candidates</th><th className="n">Validated</th><th className="n">Waiting</th><th className="n">Blocks</th><th className="n">Last activity</th><th />
          </tr></thead>
          <tbody>
            {list.map((x) => (
              <tr key={x.target} className={x.target === cur ? "sel" : ""} onClick={() => setCur(x.target)} style={{ cursor: "pointer" }}>
                <td className="name">{x.target}{x.sitting_open && <span className="green" title="Sitting open"> ●</span>}{x.freeroam && <span className="tag free" title="Freeroam: lab/CTF, no scope limits or approvals (AGENTS.md §13)">FREE</span>}</td>
                <td className={x.status === "active" ? "green" : "muted"}>{x.freeroam ? "freeroam" : <>{x.status} <span className="soft">{x.tier}</span></>}</td>
                <td className="n">{x.subdomains}{d(x.new_subs)}</td>
                <td className="n">{x.live}{d(x.new_live)}</td>
                <td className="n">{x.urls}</td>
                <td className={"n" + (x.unjudged ? " yellow" : "")}>{x.candidates}</td>
                <td className={"n" + (x.validated ? " green" : "")}>{x.validated}</td>
                <td className={"n" + (x.pending.length ? " red" : "")}>{x.pending.length}</td>
                <td className={"n" + (x.blocks ? " red" : "")}>{x.blocks}</td>
                <td className="n soft">{x.last_activity ? ago(x.last_activity) + " ago" : "never"}</td>
                <td>{!x.in_hunts && <button className="btn sm ghost" onClick={(e) => { e.stopPropagation(); adopt(x.target); }} title="Move this folder into the Hunts directory">Move to Hunts</button>}</td>
              </tr>
            ))}
          </tbody>
        </table>
      ) : !s.isLoading && (
        <div className="col" style={{ maxWidth: "70ch", paddingTop: 8 }}>
          <div className="big">No sessions yet</div>
          <p className="prose" style={{ margin: 0 }}>A session is one bug bounty program: its scope, rules, recon, findings and reports, in one folder under {s.data?.hunts_dir}. The wizard asks for the program's rules and scope, then you can start passive recon for free.</p>
          <div><button className="btn pri" onClick={() => go("NEW")}>Start a session</button></div>
        </div>
      )}

      {me && (
        <>
          <h3>What to do next on {me.target}</h3>
          {me.blocked_hosts.length > 0 && (
            <div className="note red">Anti-bot blocked {me.blocked_hosts.length} host{me.blocked_hosts.length > 1 ? "s" : ""}: {me.blocked_hosts.slice(0, 8).join(", ")}{me.blocked_hosts.length > 8 ? ` and ${me.blocked_hosts.length - 8} more` : ""}. Results there are incomplete, not "nothing found". Solve the challenge in your browser, then import the cookies with <code>req cookies import {me.target}</code>.
              {me.blocked_hosts.length > 8 && <> <button className="btn sm" onClick={() => go("LOGS")}>Open LOGS (all blocks are on its blocks tab)</button></>}</div>
          )}
          <div className="col">
            {me.suggestions.map((sg: string, i: number) => <Move key={i} s={sg} me={me} run={run} go={go} />)}
            {!me.suggestions.length && <span className="soft">Nothing{me.ignored?.length ? " else" : ""} is waiting. Rank the hunt list (F6) or read the attack surface (F4).</span>}
            {me.ignored?.length > 0 && (
              <div className="row soft">
                <FixButton f={{ tab: "form", ignored: true }} label="Review in SCOP" />
                <span>Ignored for now in SCOP, so no reminders: {me.ignored.join(", ")}.</span>
              </div>
            )}
          </div>
          <h3>State</h3>
          <div className="kv">
            <span>Recon</span><span>{me.subdomains} subdomains, {me.live} live web services, {me.urls} URLs</span>
            <span>Hunt list</span><span>{me.hunt_rows ? `${me.hunt_rows} items, ${me.hunt_todo} to do` : <span className="muted">empty</span>}</span>
            <span>Findings</span><span>{me.candidates} candidates ({me.unjudged} without a verdict), {me.refuted} refuted, {me.validated} validated</span>
            <span>Pipelines</span>
            <span className="row" style={{ gap: 14 }}>
              {Object.entries(me.pipelines).map(([p, ts]: any) => (
                <span key={p}><span className="soft">{PIPE_LABEL[p] || p}</span> <span className={ts ? "" : "muted"}>{ts ? ago(ts) + " ago" : "never"}</span></span>
              ))}
            </span>
            <span>Folder</span><span className="soft">{me.path}</span>
          </div>
        </>
      )}
      {!me && list.length > 0 && <p className="prose">Select a program to see what to do next. Selecting it starts a sitting, which the journal records.</p>}
    </div>
  );
}
