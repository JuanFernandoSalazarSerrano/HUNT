import { useEffect, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { api } from "../api";
import { Err, JobLog, NeedSession, useGlobal, useHunt, useT } from "../ui";

const ABOUT: Record<string, string> = {
  recon: "Asset inventory. Prefer the free recon pipelines; use this only when they fail.",
  mapper: "Ranks notes/attack-surface.md from SUMMARY.md. You reorder it before hunters run.",
  scanner: "Re-checks nuclei hits by hand and writes credible ones as candidates.",
  hunter: "ONE bug class per run, on your ranked hunt list. Writes candidates with a precise Claim.",
  validator: "Deny agent. Gets ONLY the target + candidate path and tries to refute it.",
  reporter: "Drafts a platform-ready report from a finding YOU validated.",
  monitor: "Summarises what changed since the last run.",
};

export default function Agents() {
  const { cur, flash, ask, agentPreset, setAgentPreset } = useHunt();
  const qc = useQueryClient();
  const g = useGlobal();
  const o = useT<any>(cur, "agents", `/api/sessions/${cur}/agents`);
  const [agent, setAgent] = useState("mapper");
  const [cls, setCls] = useState("");
  const [file, setFile] = useState("");
  const [asset, setAsset] = useState("");
  const [job, setJob] = useState<any>(null);
  const [after, setAfter] = useState<any>(null);
  useEffect(() => {
    if (!agentPreset) return;
    setAgent(agentPreset.agent); setFile(agentPreset.file || ""); setAsset(agentPreset.asset || "");
    setAgentPreset(null);
  }, [agentPreset, setAgentPreset]);
  if (!cur) return <NeedSession />;
  const d = o.data;
  const running = (g.data?.running || []).find((j: any) => j.target === cur);

  const launch = async () => {
    const body = { agent, cls, file, asset };
    try {
      const pre = await api(`/api/sessions/${cur}/agents`, { body: { ...body, dry_run: true } });
      const ok = await ask({
        title: `Launch the ${agent} agent?`, ok: `Launch ${agent}`,
        body: <div className="col">
          <div className="kv"><span>Cost</span><b className={pre.cost === "HIGH" ? "red" : ""}>{pre.cost} (Claude tokens)</b><span>Turn limit</span><span>{d?.config?.max_turns}</span></div>
          <div><span className="amber">Prompt</span><pre>{pre.prompt}</pre></div>
          <div className="muted">Command: <code>{pre.argv.map((a: string) => (a.includes(" ") ? JSON.stringify(a) : a)).join(" ")}</code><br />cwd: {pre.cwd}</div>
          {agent === "validator" && <div className="note">The validator gets only the target and the file path, never the hunter's reasoning.</div>}
          <div className="muted">Launching counts as your explicit request under CLAUDE.md. The free pipelines cost nothing.</div>
        </div>,
      });
      if (!ok) return;
      const before = { pending: g.data?.pending || 0, blocks: g.data?.blocks || 0 };
      const r = await api(`/api/sessions/${cur}/agents`, { body: { ...body, confirm: true } });
      setJob(r.job); setAfter({ before }); flash(`${agent} launched`);
      qc.invalidateQueries({ queryKey: ["state"] });
    } catch (e: any) { flash(e.message, true); }
  };
  const ended = async (j: any) => {
    const s = await api("/api/state").catch(() => null);
    setJob({ ...j });
    if (s && after) setAfter({ ...after, now: { pending: s.pending, blocks: s.blocks }, cost: j.meta?.cost_usd });
    qc.invalidateQueries({ queryKey: ["t", cur] }); qc.invalidateQueries({ queryKey: ["state"] });
  };
  const needs = agent === "hunter" ? !cls : agent === "validator" || agent === "reporter" ? !file : false;

  return (
    <div className="col">
      <Err e={o.error} />
      {d && !d.claude_found && <div className="note red"><code>{d.config.claude_bin}</code> isn't on PATH for the terminal backend. Set <code>claude_bin</code> in 80-terminal/config.json.</div>}
      <div className="row">
        {(d?.agents || []).map((a: string) => (
          <span key={a} className={"tab" + (agent === a ? " on" : "")} onClick={() => { setAgent(a); setFile(""); }}>
            {a} <span className={d.cost?.[a] === "HIGH" ? "red" : "muted"}>{String(d.cost?.[a] ?? "?").split(",")[0]}</span>
          </span>
        ))}
      </div>
      <div className="muted">{ABOUT[agent]}</div>
      <div className="row">
        {agent === "hunter" && <>
          <label className="f">class<select className="in" value={cls} onChange={(e) => setCls(e.target.value)}><option value="">Pick a bug class</option>{d?.classes.map((c: string) => <option key={c}>{c}</option>)}</select></label>
          <label className="f">hunt-list item (optional)<select className="in" value={asset} onChange={(e) => setAsset(e.target.value)}><option value="">Whole ranked list</option>{d?.hunt.map((h: string) => <option key={h}>{h}</option>)}</select></label>
        </>}
        {agent === "validator" && <label className="f">candidate<select className="in" value={file} onChange={(e) => setFile(e.target.value)}><option value="">Pick a candidate</option>{d?.candidates.map((c: string) => <option key={c} value={c}>{c.split("/").pop()}</option>)}</select></label>}
        {agent === "reporter" && <label className="f">validated finding<select className="in" value={file} onChange={(e) => setFile(e.target.value)}><option value="">Pick a validated finding</option>{d?.validated.map((c: string) => <option key={c} value={c}>{c.split("/").pop()}</option>)}</select></label>}
        <button className="btn pri" style={{ alignSelf: "flex-end" }} disabled={needs || !!running || g.data?.stop} onClick={launch}>Review and launch</button>
        {running && <span className="yellow" style={{ alignSelf: "flex-end" }}>Wait for {running.label} to finish: one job per program at a time.</span>}
      </div>
      {after?.now && (
        <div className={"note" + (after.now.pending > after.before.pending || after.now.blocks > after.before.blocks ? " red" : " green")}>
          Agent finished{after.cost ? ` · $${Number(after.cost).toFixed(3)}` : ""}. Waiting on you: {after.before.pending} before, <b>{after.now.pending}</b> now. Blocks: {after.before.blocks} before, <b>{after.now.blocks}</b> now.
          {after.now.blocks > after.before.blocks && " Hosts got BLOCKED: the result is incomplete, not \"nothing found\"."}
        </div>
      )}
      {job && <><h3>{job.label} · {job.running === false || job.ended ? `rc=${job.rc}` : "running"}</h3><JobLog key={job.id} jobId={job.id} height={360} onEnd={ended} /></>}
      {!job && running?.kind === "agent" && <JobLog key={running.id} jobId={running.id} height={360} onEnd={ended} />}
    </div>
  );
}
