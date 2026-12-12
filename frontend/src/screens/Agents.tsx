import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ago, api } from "../api";
import { Err, JobLog, NeedSession, useAsks, useGlobal, useHunt, useT } from "../ui";
import Teacher, { type TeacherPreset } from "./Teacher";

const ABOUT: Record<string, string> = {
  recon: "Asset inventory. Prefer the free recon pipelines; use this only when they fail.",
  mapper: "Ranks notes/attack-surface.md from SUMMARY.md. You reorder it before hunters run.",
  scanner: "Re-checks nuclei hits by hand and writes credible ones as candidates.",
  hunter: "ONE bug class per run, on your ranked hunt list. Writes candidates with a precise Claim.",
  validator: "Deny agent. Gets ONLY the target + candidate path and tries to refute it.",
  reporter: "Drafts a platform-ready report from a finding YOU validated.",
  monitor: "Summarises what changed since the last run.",
  teacher: "Talk to it about what the other agents did here: what they found and why, where the evidence is, how to test it yourself. Reads only.",
};

/** The question "Ask the teacher about this run" fills in. */
const aboutRun = (label: string, id: string) =>
  `Walk me through the ${label} run (job ${id}): what it tried, what it found, what was blocked or refused, and what I should check myself.`;

type Refused = { id?: string; tool: string; what: string };
type PermEntry = { entry: string; kind: string; ok: boolean; found: boolean; paths: string[]; why: string; risky?: string };
type Perms = {
  allow: string[]; custom: boolean; defaults: string[]; risky: Record<string, string>; locked: string[]; noread: string[];
  entries: PermEntry[];
  // freeroam sessions only (AGENTS.md §13): added to `allow` for runs on a lab/CTF session
  lab: string[]; lab_custom: boolean; lab_defaults: string[]; lab_entries: PermEntry[];
  rules: { allow: number; deny: number }; root: string; home: string; add_dirs: string[];
};

const NAME = /^[A-Za-z0-9][A-Za-z0-9_.+-]{0,63}$/;
const SCRIPT = /^(10-tools|30-automation)\/[A-Za-z0-9_.+/-]{1,200}$/;
const INTERP = new Set(["python3", "python", "bash", "sh"]);
// wrappers run the next word: suggest that program, never the wrapper (allowing `command` would allow everything)
const WRAP = new Set(["command", "builtin", "exec", "nohup", "time", "nice", "ionice", "stdbuf", "timeout", "sudo", "env", "xargs", "watch", "unbuffer"]);

// shell words, not programs: never offered as an Allow button
const KEYWORDS = new Set(["for", "while", "until", "do", "done", "if", "then", "else", "elif", "fi", "case", "esac", "select",
  "function", "in", "!", "{", "}", "[[", "]]", "(", ")", "[", "cd", "export", "local", "read", "set", "unset", "shift",
  "return", "exit", "break", "continue", "true", "false", "test"]);

/** The command with quoted text emptied and any heredoc body cut off: both are data (patterns, URLs), never commands. */
function shellOnly(cmd: string): string {
  const hd = cmd.indexOf("<<");
  if (hd >= 0) { const nl = cmd.indexOf("\n", hd); if (nl >= 0) cmd = cmd.slice(0, nl); }
  let out = "", q = "";
  for (let i = 0; i < cmd.length; i++) {
    const ch = cmd[i];
    if (q) {
      if (q === '"' && ch === "\\") { i++; continue; }
      if (ch === q) { q = ""; out += ch; }
      continue;
    }
    if (ch === "\\") { out += ch + (cmd[i + 1] ?? ""); i++; continue; }
    if (ch === "'" || ch === '"') q = ch;
    out += ch;
  }
  return out;
}

// shapes Claude Code can't check ahead: they always reach the human as a question, so the list can't cover them
function trick(cmd: string): string {
  const c = shellOnly(cmd);
  const shape = cmd.includes(`'"'"'`) || /(^|[\s;&|(])(for|while|until|select)\s/.test(c) || /\$\(|`|<<|\$\{?[A-Za-z_]/.test(c)
    || /(^|&&|;|\|\||\n)\s*[A-Za-z_][A-Za-z0-9_]*=[^\s;&|]*\s+[^\s;&|]/.test(c) || /(^|&&|;)\s*cd\s/.test(c);
  return shape ? "TRICK" : "";
}

function suggest(cmd: string, p: Perms): string[] {
  const out: string[] = [];
  for (const seg of shellOnly(cmd).split(/&&|\|\||;|\||\n|\$\(|`/)) {
    let toks = seg.trim().split(/\s+/).filter(Boolean);
    if (["for", "select", "case", "function"].includes(toks[0])) continue;   // a loop header: its words are data
    for (let n = 0; n < 8 && toks.length; n++) {
      if (/^[A-Za-z_][A-Za-z0-9_]*=/.test(toks[0]) || (KEYWORDS.has(toks[0]) && toks[0] !== "cd")) toks = toks.slice(1);
      else if (WRAP.has(toks[0])) { toks = toks.slice(1); while (toks.length && (toks[0].startsWith("-") || /^\d+[smhd]?$/.test(toks[0]))) toks = toks.slice(1); }
      else break;
    }
    if (!toks.length || KEYWORDS.has(toks[0]) || /[$<>'"]/.test(toks[0])) continue;
    let t = toks[0];
    if (INTERP.has(t) && toks[1] && !toks[1].startsWith("-")) t = toks[1];
    if (t.startsWith("~/")) t = p.home + t.slice(1);
    if (t.startsWith(p.root + "/")) t = t.slice(p.root.length + 1);
    if (t.startsWith("./")) t = t.slice(2);
    let e = t.startsWith("10-tools/bin/") ? t.slice(13) : SCRIPT.test(t) && !t.includes("..") ? t : t.split("/").pop() || "";
    e = e.replace(/[)"']+$/, "");
    if ((NAME.test(e) || SCRIPT.test(e)) && !WRAP.has(e) && !KEYWORDS.has(e) && !out.includes(e)) out.push(e);
  }
  return out;
}

/** The launch dialog's command, with the long rule lists folded (they're in the Permissions box). */
function shortArgv(argv: string[]): string {
  const out: string[] = [];
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--allowedTools" || a === "--disallowedTools") {
      let n = 0;
      while (i + 1 < argv.length && !argv[i + 1].startsWith("--")) { i++; n++; }
      out.push(`${a} ‹${n} rules›`);
    } else if (a === "--append-system-prompt" && i + 1 < argv.length) {
      i++; out.push(`${a} ‹note for agents›`);
    } else if (a === "--mcp-config" && i + 1 < argv.length) {
      i++; out.push(`${a} ‹HUNT's permission bridge›`);
    } else out.push(a.includes(" ") ? JSON.stringify(a) : a);
  }
  return out.join(" ");
}

function EntryTags({ entries }: { entries: PermEntry[] }) {
  return (
    <div>
      {entries.map((e) => (
        <span key={e.entry} className={"tag" + (!e.ok ? " bad" : !e.found ? " miss" : e.risky ? " risky" : "")}
          title={!e.ok || !e.found ? e.why : e.kind === "pipelines" ? `the ${e.paths.length} pipelines in pipelines.conf` : e.risky ? `${e.paths.join(", ")} · ${e.risky}` : e.paths.join(", ")}>
          {e.entry === "@pipelines" ? `@pipelines (${e.paths.length})` : e.entry}{!e.ok ? " ✗" : !e.found ? " ?" : ""}
        </span>
      ))}
    </div>
  );
}

function PermsBox({ open, setOpen, p, save }: { open: boolean; setOpen: (b: boolean) => void; p?: Perms; save: (lines: string[] | null, lab?: boolean) => Promise<boolean> }) {
  const [edit, setEdit] = useState<string | null>(null);
  const [lab, setLab] = useState(false);       // the editor holds the freeroam lab list
  if (!p) return null;
  const bad = p.entries.filter((e) => !e.ok || !e.found);
  const labBad = (p.lab_entries || []).filter((e) => !e.ok || !e.found);
  return (
    <div className="perms">
      <div className="row" style={{ alignItems: "center" }}>
        <button className="btn sm" onClick={() => setOpen(!open)} aria-expanded={open}>{open ? "Hide" : "Show"} permissions</button>
        <span className="muted">
          Agents may run <b>{p.allow.length}</b> commands without asking ({p.custom ? "your list" : "the defaults"}).
          Anything else comes to you as a question while the agent waits. Human-only files are always locked.
          {bad.length > 0 && <span className="yellow"> {bad.length} entr{bad.length === 1 ? "y isn't" : "ies aren't"} usable.</span>}
        </span>
      </div>
      {open && (
        <div className="col">
          <div className="muted">
            Agents started here run headless (<code>claude -p</code>). A command on this list runs straight away; anything else
            comes to you as a question (top of AGNT, and <b>Agent asks</b> in the status bar) while the agent waits: Allow once,
            Always allow (adds it here), or Deny with a note. Each name covers every way an agent types it (<code>req …</code>, <code>10-tools/bin/req …</code>,
            the full path, <code>python3 &lt;script&gt;</code>). A name can't see flags: an allowed <code>nuclei</code> can run any templates,
            so the tier rules still bind the agent, and every target command is in agent-actions.log. Saved in <code>80-terminal/config.json</code> → <code>agent_allow</code>.
          </div>
          {edit === null ? (
            <>
              <EntryTags entries={p.entries} />
              {bad.map((e) => <div key={e.entry} className="note">{e.entry}: {e.why}. It's ignored until fixed.</div>)}
              <div className="row">
                <button className="btn sm" onClick={() => { setLab(false); setEdit(p.allow.join("\n")); }}>Edit list</button>
                {p.custom && <button className="btn sm" onClick={() => save(null)}>Back to the defaults</button>}
              </div>
              <div className="free-perms">
                <div className="muted"><b className="free-word">Freeroam sessions also get</b> ({p.lab_custom ? "your lab list" : "the default lab list"}):
                  the T2 tools a lab or CTF needs, since T2 needs no approval there (AGENTS.md §13). Only runs on a freeroam session
                  get them; <b>Always allow</b> on a freeroam run adds here, never to the list above, so a tool you allow in a lab is
                  never allowed on a bug-bounty program. Saved in <code>config.json</code> → <code>agent_allow_freeroam</code>.</div>
                <EntryTags entries={p.lab_entries || []} />
                {labBad.map((e) => <div key={e.entry} className="note">{e.entry}: {e.why}. It's ignored until fixed.</div>)}
                <div className="row">
                  <button className="btn sm" onClick={() => { setLab(true); setEdit((p.lab || []).join("\n")); }}>Edit lab list</button>
                  {p.lab_custom && <button className="btn sm" onClick={() => save(null, true)}>Lab list back to the defaults</button>}
                </div>
              </div>
              <details>
                <summary className="muted">Always locked, whatever the list says ({p.rules.deny} rules)</summary>
                <div className="muted">Agents can't write: {p.locked.map((l) => <code key={l} className="tag">{l}</code>)}</div>
                <div className="muted">Agents can't read: {p.noread.map((l) => <code key={l} className="tag">{l}</code>)} (the API keys and req's cookie jars;
                  test accounts in <code>.secrets/targets/&lt;t&gt;.env</code> stay readable for hunters and the validator).</div>
                <div className="muted">The locks stop Claude's file tools, shell redirects and file commands. A tool's own output option
                  (<code>anew &lt;file&gt;</code>, <code>httpx -o &lt;file&gt;</code>) isn't seen, which is why interpreters, curl and file tools aren't on the default list.</div>
              </details>
            </>
          ) : (
            <div className="col">
              <div className="muted">{lab && <><b className="free-word">Freeroam lab list:</b> added to the main list only for runs on a freeroam session. </>}
                One per line: a command name (<code>httpx</code>), a script under <code>10-tools/</code> or <code>30-automation/</code>,
                or <code>@pipelines</code> (every pipeline in pipelines.conf). Lines starting with # are ignored.</div>
              <textarea className="in" style={{ minHeight: 220, fontSize: 12 }} value={edit} spellCheck={false} aria-label={lab ? "Commands agents may also run on a freeroam session" : "Commands agents may run"}
                onChange={(e) => setEdit(e.target.value)} />
              <div className="row">
                <button className="btn pri sm" onClick={async () => { if (await save(edit.split("\n"), lab)) setEdit(null); }}>{lab ? "Save lab list" : "Save list"}</button>
                <button className="btn sm" onClick={() => setEdit(null)}>Cancel</button>
                <button className="btn sm" onClick={() => setEdit((lab ? p.lab_defaults : p.defaults).join("\n"))}>Fill in the defaults</button>
              </div>
            </div>
          )}
        </div>
      )}
    </div>
  );
}

function RefusedNote({ refused, p, title, allow, lab }: { refused: Refused[]; p?: Perms; title: string; allow: (names: string[]) => void; lab?: boolean }) {
  if (!refused.length) return null;
  const have = new Set([...(p?.allow || []), ...(lab ? p?.lab || [] : [])]);
  return (
    <div className="note red">
      <b>{title}: {refused.length} {refused.length === 1 ? "command was" : "commands were"} refused</b> (you said no, nobody answered
      in time, or a locked file), so the result is incomplete, not "nothing found". Allow what's safe, then run the agent again.
      <div className="col" style={{ marginTop: 4 }}>
        {refused.map((r, i) => {
          // a shape Claude Code always refuses (loop, prefix, quote trick, cd): an Allow button wouldn't help this line
          const tr = r.tool === "Bash" ? trick(r.what) : "";
          const names = r.tool === "Bash" && p && !tr ? suggest(r.what, p).filter((n) => !have.has(n)) : [];
          return (
            <div key={(r.id || "") + i} className="row" style={{ alignItems: "baseline" }}>
              <code className="refused" title={r.what}>{r.tool}: {r.what}</code>
              {r.tool !== "Bash" && <span className="muted">locked: a human-only file, or one outside the folders agents may use</span>}
              {r.tool === "Bash" && !names.length && <span className="muted">{(tr && "lines like this (a loop, $(…), a $VARIABLE, a VAR=value prefix, a cd, a quote trick) can't be checked ahead, so they always come to you as a question while the agent runs: nothing to add to the list") || "already on the list (if it's refused again: a locked file, a shell trick, or a name HUNT can't find)"}</span>}
              {names.map((n) => (
                <button key={n} className={"btn sm" + (p?.risky[n] ? " danger" : "")} onClick={() => allow([n])}
                  title={(p?.risky[n] ? `Careful: ${n} ${p.risky[n]}. ` : "") + (lab ? `Add ${n} to the freeroam lab list (bug-bounty sessions still ask)` : `Add ${n} to the list`)}>Allow {n}{lab ? " in labs" : ""}</button>
              ))}
            </div>
          );
        })}
      </div>
    </div>
  );
}

/** An agent waiting for a yes or no (permbridge.py). The agent sits still until one of these is pressed. */
function Asks({ asks, answer }: { asks: any[]; answer: (q: any, decision: string, note: string) => void }) {
  const [notes, setNotes] = useState<Record<string, string>>({});
  if (!asks.length) return null;
  return (
    <div className="col">
      {asks.map((q) => {
        const risky = Object.entries(q.risky || {}) as [string, string][];
        const note = notes[q.id] || "";
        return (
          <div key={q.id} className="note ask">
            <div><b>{q.label || q.agent || "An agent"}</b>{q.target ? ` on ${q.target}` : ""} wants to use <b>{q.tool}</b> and is waiting for you
              <span className="muted"> · asked {ago(q.asked)} ago · it waits {Math.round((q.wait || 900) / 60)} min, then carries on without it</span></div>
            <pre className="ask-what">{q.what}</pre>
            {risky.map(([n, why]) => <div key={n} className="red">Careful: <code>{n}</code> {why}.</div>)}
            {q.tool === "Bash" && !q.plain && <div className="muted">It runs code HUNT can't read ahead (a loop, $(…), a $VARIABLE, a redirect into a file), so only Allow once fits.</div>}
            <div className="row">
              <button className="btn go sm" onClick={() => answer(q, "once", note)}>Allow once</button>
              {q.tool === "Bash" && q.plain && q.missing?.length > 0 && (
                <button className={"btn sm" + (risky.length ? " danger" : "")} onClick={() => answer(q, "always", note)}
                  title={q.freeroam ? "Allow it now and add it to the freeroam lab list: later runs on freeroam sessions won't ask again; bug-bounty sessions still ask"
                    : "Allow it now and add it to the Permissions list: this run and later ones won't ask again"}>Always allow {q.missing.join(", ")}{q.freeroam ? " in labs" : ""}</button>
              )}
              <button className="btn danger sm" onClick={() => answer(q, "deny", note)}>Deny</button>
              <input className="in" style={{ flex: 1, minWidth: 260 }} placeholder="Note for the agent (optional): why not, or what to do instead" value={note} maxLength={500}
                onChange={(e) => setNotes((x) => ({ ...x, [q.id]: e.target.value }))} />
            </div>
          </div>
        );
      })}
    </div>
  );
}

type HuntItem = { n: number; asset: string; status: string };

// "#3 · landweb /checkhdf?hdf=…" for the hunt-list picker: the rank the HUNT tab shows, the asset without its markdown.
function huntLabel(h: HuntItem): string {
  const a = h.asset.replace(/\*\*|`/g, "").replace(/\s+/g, " ").trim();
  const short = a.length > 110 ? a.slice(0, 109) + "…" : a;
  return `#${h.n} · ${short}` + (h.status !== "todo" ? ` (${h.status})` : "");
}

export default function Agents() {
  const { cur, flash, ask, agentPreset, setAgentPreset } = useHunt();
  const qc = useQueryClient();
  const g = useGlobal();
  const o = useT<any>(cur, "agents", `/api/sessions/${cur}/agents`);
  const pq = useQuery<Perms>({ queryKey: ["agentperms"], queryFn: () => api("/api/agents/permissions") });
  const sq = useQuery<any>({ queryKey: ["sessions"], queryFn: () => api("/api/sessions") });
  const curFree = !!(sq.data?.sessions || []).find((x: any) => x.target === cur)?.freeroam;   // AGENTS.md §13
  const [agent, setAgent] = useState("mapper");
  const [cls, setCls] = useState("");
  const [text, setText] = useState("");
  const [file, setFile] = useState("");
  const [asset, setAsset] = useState("");
  const [job, setJob] = useState<any>(null);
  const [afters, setAfters] = useState<Record<string, any>>({});
  const [permOpen, setPermOpen] = useState(false);
  const [tq, setTq] = useState<TeacherPreset | null>(null);
  const asks = useAsks();
  useEffect(() => {
    if (!agentPreset) return;
    if (agentPreset.agent === "teacher") { setAgent("teacher"); if (agentPreset.q) setTq({ q: agentPreset.q, send: !!agentPreset.send }); }
    else if (agentPreset.agent) { setAgent(agentPreset.agent); setFile(agentPreset.file || ""); setAsset(agentPreset.asset || ""); }
    if (agentPreset.perms) setPermOpen(true);
    setAgentPreset(null);
  }, [agentPreset, setAgentPreset]);
  if (!cur) return <NeedSession />;
  const d = o.data;
  const p = pq.data;
  const runs: any[] = (g.data?.running || []).filter((j: any) => j.target === cur);
  const agentRuns = runs.filter((j) => j.kind === "agent");
  const maxHunters = Number(d?.config?.max_hunters ?? 3);
  // only hunters run side by side (req's rate limit is shared across processes); anything else runs alone
  const blocker = runs.find((j) => agent !== "hunter" || j.group !== "hunter");
  const busy = blocker ? `Wait for ${blocker.label} to finish: one job per program at a time (only hunters run side by side).`
    : agent === "hunter" && runs.length >= maxHunters ? `${runs.length} hunters are running: the most at once is ${maxHunters} (max_hunters in 80-terminal/config.json).` : "";
  const after = job ? afters[job.id] : null;

  /** Save the list (null = back to the defaults), or with lab the freeroam lab list. Entries that hand agents a way
   *  around the rules need a yes first. */
  const save = async (lines: string[] | null, lab = false): Promise<boolean> => {
    let allow: string[] | null = null;
    if (lines) {
      allow = lines.map((l) => l.trim()).filter((l) => l && !l.startsWith("#"));
      const had = lab ? p?.lab || [] : p?.allow || [];
      const risky = allow.filter((n) => p?.risky[n] && !had.includes(n));
      if (risky.length) {
        const ok = await ask({
          title: `Let agents run ${risky.join(", ")} without asking${lab ? " on freeroam sessions" : ""}?`, ok: "Allow anyway", danger: true,
          body: <div className="col">{risky.map((n) => <div key={n}><code>{n}</code> {p!.risky[n]}.</div>)}
            <div className="muted">Agents would no longer be held to req and the scope check for this{lab ? " in your labs" : ""}. You can remove it again here.</div></div>,
        });
        if (!ok) return false;
      }
    }
    try {
      const body = lab ? (allow ? { lab: allow } : { lab_reset: true }) : (allow ? { allow } : { reset: true });
      await api("/api/agents/permissions", { method: "PUT", body });
      flash((lab ? "Freeroam lab list" : "Agent permissions") + (allow ? " saved" : " back to the defaults"));
      qc.invalidateQueries({ queryKey: ["agentperms"] });
      return true;
    } catch (e: any) { flash(e.message, true); return false; }
  };
  // keep the list's unusable entries (a refused name, shell signs) out, or saving it fails and the button does nothing
  const answer = async (q: any, decision: string, note: string) => {
    if (decision === "always" && Object.keys(q.risky || {}).length) {
      const ok = await ask({
        title: `Always let agents run ${Object.keys(q.risky).join(", ")}?`, ok: "Always allow", danger: true,
        body: <div className="col">{Object.entries(q.risky).map(([n, why]: any) => <div key={n}><code>{n}</code> {why}.</div>)}
          <div className="muted">Agents would no longer be asked for this. Allow once answers only this question.</div></div>,
      });
      if (!ok) return;
    }
    try {
      await api(`/api/agents/asks/${q.id}`, { body: { decision, message: note } });
      flash(decision === "deny" ? "Refused: the agent carries on without it" : decision === "always" ? (q.freeroam ? "Allowed, and added to the freeroam lab list" : "Allowed, and added to the list") : "Allowed once");
      qc.invalidateQueries({ queryKey: ["asks"] });
      if (decision === "always") qc.invalidateQueries({ queryKey: ["agentperms"] });
    } catch (e: any) { flash(e.message, true); qc.invalidateQueries({ queryKey: ["asks"] }); }
  };
  const allowNames = (names: string[]) => {
    if (!p) return;
    if (curFree) {   // a freeroam session's Allow goes to the lab list: it must never unlock a bug-bounty program
      const badLab = new Set((p.lab_entries || []).filter((e) => !e.ok).map((e) => e.entry));
      save([...p.lab.filter((n) => !badLab.has(n)), ...names.filter((n) => !p.lab.includes(n))], true);
      return;
    }
    const bad = new Set(p.entries.filter((e) => !e.ok).map((e) => e.entry));
    save([...p.allow.filter((n) => !bad.has(n)), ...names.filter((n) => !p.allow.includes(n))]);
  };

  const launch = async () => {
    const body = { agent, cls, text: cls === "custom" ? text : "", file, asset };
    try {
      const pre = await api(`/api/sessions/${cur}/agents`, { body: { ...body, dry_run: true } });
      const ok = await ask({
        title: `Launch the ${agent} agent?`, ok: `Launch ${agent}`,
        body: <div className="col">
          <div className="kv"><span>Cost</span><b className={pre.cost === "HIGH" ? "red" : ""}>{pre.cost} (Claude tokens)</b><span>Turn limit</span><span>{d?.config?.max_turns}</span></div>
          <div><span className="amber">Prompt</span><pre>{pre.prompt}</pre></div>
          <div className="muted">It may run {pre.allow?.length ?? "?"} commands without asking{curFree ? `, plus the ${p?.lab?.length ?? "?"} on the freeroam lab list` : ""} (AGNT → Permissions). Anything else comes to you as a question while it waits; human-only files stay locked.</div>
          <div className="muted">Command: <code>{shortArgv(pre.argv)}</code><br />cwd: {pre.cwd}</div>
          {agent === "validator" && <div className="note">The validator gets only the target and the file path, never the hunter's reasoning.</div>}
          <div className="muted">Launching counts as your explicit request under CLAUDE.md. The free pipelines cost nothing.</div>
        </div>,
      });
      if (!ok) return;
      const before = { pending: g.data?.pending || 0, blocks: g.data?.blocks || 0 };
      const r = await api(`/api/sessions/${cur}/agents`, { body: { ...body, confirm: true } });
      setJob(r.job); setAfters((a) => ({ ...a, [r.job.id]: { before } })); flash(`${agent} launched`);
      qc.invalidateQueries({ queryKey: ["state"] });
    } catch (e: any) { flash(e.message, true); }
  };
  // Continue: resume a finished run's own Claude conversation (after a usage limit, a kill, or to keep going)
  const cont = async (id: string) => {
    try {
      const pre = await api(`/api/sessions/${cur}/agents`, { body: { resume: id, dry_run: true } });
      const ok = await ask({
        title: `Continue ${pre.label}?`, ok: "Continue run",
        body: <div className="col">
          <div>It resumes the same Claude conversation (session <code>{String(pre.session_id).slice(0, 8)}</code>), so it remembers what it did and what it was about to do. It is told to look at the current state first: STOP, HELM, your decisions in HITL, the files it was writing and the action log, and not to resend logged requests.</div>
          <div className="kv"><span>Cost</span><b className={pre.cost === "HIGH" ? "red" : ""}>{pre.cost} (Claude tokens)</b><span>Note</span><span>its first turn re-reads the conversation so far</span></div>
          <div><span className="amber">Prompt</span><pre>{pre.prompt}</pre></div>
          <div className="muted">Command: <code>{shortArgv(pre.argv)}</code><br />cwd: {pre.cwd}</div>
          <div className="muted">Or continue it yourself in a terminal, answering its permission prompts there: <code>cd {pre.cwd} && claude --resume {pre.session_id}</code></div>
        </div>,
      });
      if (!ok) return;
      const before = { pending: g.data?.pending || 0, blocks: g.data?.blocks || 0 };
      const r = await api(`/api/sessions/${cur}/agents`, { body: { resume: id, confirm: true } });
      setJob(r.job); setAfters((a) => ({ ...a, [r.job.id]: { before } })); flash(`${r.job.label} launched`);
      qc.invalidateQueries({ queryKey: ["state"] });
    } catch (e: any) { flash(e.message, true); }
  };
  const ended = async (j: any) => {
    const s = await api("/api/state").catch(() => null);
    setJob((x: any) => (x && x.id !== j.id ? x : { ...j }));
    if (s) setAfters((a) => (a[j.id] ? { ...a, [j.id]: { ...a[j.id], now: { pending: s.pending, blocks: s.blocks }, cost: j.meta?.cost_usd } } : a));
    qc.invalidateQueries({ queryKey: ["t", cur] }); qc.invalidateQueries({ queryKey: ["state"] });
  };
  const kill = async (id: string) => { try { await api(`/api/jobs/${id}/kill`, { method: "POST" }); } catch (e: any) { flash(e.message, true); } };
  const needs = agent === "hunter" ? !cls || (cls === "custom" && !text.trim()) : agent === "validator" || agent === "reporter" ? !file : false;
  const jobRefused: Refused[] = job?.meta?.refused || [];
  const last = d?.last_run;
  const lastRefused: Refused[] = !job && last?.refused?.length ? last.refused : [];
  const teach = (label: string, id: string) => { setAgent("teacher"); setTq({ q: aboutRun(label, id) }); };

  const tabs = (
    <div className="row">
      {(d?.agents || []).map((a: string) => (
        <span key={a} className={"tab" + (agent === a ? " on" : "")} onClick={() => { setAgent(a); setFile(""); }}>
          {a} <span className={d.cost?.[a] === "HIGH" ? "red" : "muted"}>{String(d.cost?.[a] ?? "?").split(",")[0]}</span>
        </span>
      ))}
      {d && <span className={"tab" + (agent === "teacher" ? " on" : "")} onClick={() => setAgent("teacher")}
        title="A read-only agent you talk to about the other agents' work on this session">teacher <span className="muted">per question</span></span>}
    </div>
  );
  if (agent === "teacher") {
    return (
      <div className="col" style={{ height: "100%" }}>
        <Asks asks={asks} answer={answer} />
        <Err e={o.error} />
        {tabs}
        <Teacher cur={cur} preset={tq} clearPreset={() => setTq(null)} />
      </div>
    );
  }

  return (
    <div className="col">
      <Asks asks={asks} answer={answer} />
      <Err e={o.error} />
      <Err e={pq.error} />
      {d && !d.claude_found && <div className="note red"><code>{d.config.claude_bin}</code> isn't on PATH for the terminal backend. Set <code>claude_bin</code> in 80-terminal/config.json.</div>}
      {tabs}
      <div className="muted">{ABOUT[agent]}</div>
      <div className="row">
        {agent === "hunter" && <>
          <label className="f">class<select className="in" value={cls} onChange={(e) => setCls(e.target.value)}><option value="">Pick a bug class</option><option value="auto">Most logical bug class for this asset</option>{d?.classes.map((c: string) => <option key={c}>{c}</option>)}<option value="custom">Write…</option></select></label>
          <label className="f">hunt-list item (optional)<select className="in" value={asset} onChange={(e) => setAsset(e.target.value)}><option value="">Whole ranked list</option>{d?.hunt.map((h: HuntItem) => <option key={h.n} value={h.asset} title={h.asset}>{huntLabel(h)}</option>)}</select></label>
        </>}
        {agent === "validator" && <label className="f">candidate<select className="in" value={file} onChange={(e) => setFile(e.target.value)}><option value="">Pick a candidate</option>{d?.candidates.map((c: string) => <option key={c} value={c}>{c.split("/").pop()}</option>)}</select></label>}
        {agent === "reporter" && <label className="f">validated finding<select className="in" value={file} onChange={(e) => setFile(e.target.value)}><option value="">Pick a validated finding</option>{d?.validated.map((c: string) => <option key={c} value={c}>{c.split("/").pop()}</option>)}</select></label>}
        <button className="btn pri" style={{ alignSelf: "flex-end" }} disabled={needs || !!busy || g.data?.stop} onClick={launch}>Review and launch</button>
        {busy && <span className="yellow" style={{ alignSelf: "flex-end" }}>{busy}</span>}
      </div>
      {agent === "hunter" && cls === "auto" && <div className="muted">The hunter picks one class itself, listed or not, and says which and why before it starts{asset ? "" : ". With no hunt-list item, it takes the top open item of the ranked list"}.</div>}
      {agent === "hunter" && cls === "custom" && (
        <label className="f">what the hunter should look for (your words go into its prompt)
          <textarea className="in" rows={3} maxLength={600} value={text} onChange={(e) => setText(e.target.value)}
            placeholder="e.g. check whether /export lets one user download another user's invoices" />
          <span className="muted">{text.length}/600</span>
        </label>
      )}
      {agentRuns.length > 0 && (
        <div className="row">
          <span className="muted">Running:</span>
          {agentRuns.map((j) => <span key={j.id} className={"tab" + (job?.id === j.id ? " on" : "")} onClick={() => setJob(j)}>{j.label} ▶</span>)}
        </div>
      )}
      <PermsBox open={permOpen} setOpen={setPermOpen} p={p} save={save} />
      {!job && last?.session_id && (
        <div className={"note" + (last.limit ? " ask" : "")}>
          {last.limit
            ? <>The last agent run ({last.label}{last.ended ? `, ${ago(last.ended)} ago` : ""}) was cut off by your usage limit: <i>{last.limit}</i>. Once it has reset, press Continue: the agent picks up the same conversation and looks at the current state first.</>
            : <>Last agent run: {last.label}, rc={last.rc}{last.ended ? `, ${ago(last.ended)} ago` : ""}. Continue picks up its conversation where it ended.</>}
          {" "}<button className={"btn sm" + (last.limit ? " go" : "")} onClick={() => cont(last.id)}>Continue {last.label}</button>
          {" "}<button className="btn sm" onClick={() => teach(last.label, last.id)} title="Open the teacher with a question about this run">Ask the teacher about it</button>
        </div>
      )}
      <RefusedNote refused={lastRefused} p={p} allow={allowNames} lab={curFree}
        title={`Last agent run (${last?.label}${last?.ended ? ", " + ago(last.ended) + " ago" : ""})`} />
      {after?.now && (
        <div className={"note" + (after.now.pending > after.before.pending || after.now.blocks > after.before.blocks || jobRefused.length ? " red" : " green")}>
          Agent finished{after.cost ? ` · $${Number(after.cost).toFixed(3)}` : ""}. Waiting on you: {after.before.pending} before, <b>{after.now.pending}</b> now. Blocks: {after.before.blocks} before, <b>{after.now.blocks}</b> now.
          {after.now.blocks > after.before.blocks && " Hosts got BLOCKED: the result is incomplete, not \"nothing found\"."}
        </div>
      )}
      <RefusedNote refused={jobRefused} p={p} allow={allowNames} lab={curFree} title="This run" />
      {job && <><h3 className="row">{job.label} · {job.running === false || job.ended ? `rc=${job.rc}` : "running"}{jobRefused.length > 0 && <span className="red"> · {jobRefused.length} refused</span>}
        {job.meta?.limit && <span className="amber"> · stopped by your usage limit</span>}
        <span className="sp" />{agentRuns.some((j) => j.id === job.id) && <button className="btn danger sm" onClick={() => kill(job.id)}>Kill {job.label}</button>}
        {(job.running === false || job.ended) && job.meta?.session_id && <button className={"btn sm" + (job.meta?.limit ? " go" : "")} onClick={() => cont(job.id)}>Continue</button>}
        {(job.running === false || job.ended) && <button className="btn sm" onClick={() => teach(job.label, job.id)} title="Open the teacher with a question about this run">Ask the teacher</button>}</h3><JobLog key={job.id} jobId={job.id} height={360} onEnd={ended} /></>}
      {!job && agentRuns[0] && <JobLog key={agentRuns[0].id} jobId={agentRuns[0].id} height={360} onEnd={ended} />}
    </div>
  );
}
