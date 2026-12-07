import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, enc } from "../api";
import { Err, Modal, useHunt } from "../ui";
import { Md, SectionModal } from "./Ask";

type Turn = { q: string; a: string; state: "running" | "done" | "error" | "stopped"; ts: number; secs?: number; model?: string;
              cost?: number; tokens_in?: number; cached?: number; tokens_out?: number; err?: string; steps?: string[] };
type Thread = { turns: Turn[]; running: boolean; cost: number; session_id: string | null };
type Info = { claude: string | null; model: string; effort: string; max_turns: number; cost: number;
              runs: { id: string; label: string; conversation: boolean; exported: string | null }[];
              counts: Record<string, number> };
export type TeacherPreset = { q: string; send?: boolean };

const EXAMPLES = ["What have the agents found so far, and what's still unproven?",
  "Walk me through the last hunter run: what it tried, what was blocked or refused, and why",
  "How do I reproduce the newest candidate myself, in Burp or with req?",
  "What is waiting for my decision in HITL, and what happens if I approve it?",
  "Which hunt-list items has no agent covered yet?"];

function meta(t: Turn): string {
  const bits = [t.model?.replace(/^claude-/, ""), t.secs != null ? `${t.secs} s` : "",
                typeof t.cost === "number" ? `~$${t.cost < 0.01 ? t.cost.toFixed(4) : t.cost.toFixed(2)}` : "",
                t.tokens_in ? `${Math.round(t.tokens_in / 1000)}k tokens in${t.cached ? `, ${Math.round(t.cached / 1000)}k from cache` : ""}` : ""];
  return bits.filter(Boolean).join(" · ");
}

/** What it's doing now, in words: the last step it took. */
function doing(steps: string[]): string {
  const s = steps[steps.length - 1] || "";
  if (s.startsWith("Read ")) return `Reading ${s.slice(5)}`;
  if (s.startsWith("Grep ")) return `Searching for ${s.slice(5)}`;
  if (s.startsWith("Glob ")) return `Listing ${s.slice(5)}`;
  if (s.startsWith("HUNT: ")) return s.slice(6);
  if (s.startsWith("“")) return s;
  return "Reading the session…";
}

/** The answer as journal lines: no code fences (each line becomes a journal bullet). */
function journalText(t: Turn): string {
  const lines = t.a.replace(/\r/g, "").split("\n").filter((l) => !/^\s*```/.test(l) && l.trim());
  return [`Asked the teacher: ${t.q.replace(/\s+/g, " ")}`, ...lines].join("\n");
}

function FileModal({ path, onClose }: { path: string; onClose: () => void }) {
  const m = /^50-targets\/([^/]+)\/(.+)$/.exec(path);
  const h = /^00-hitl\/(pending|approved|rejected)\/(.+)$/.exec(path);
  const url = m ? `/api/sessions/${enc(m[1])}/file?path=${enc(m[2])}` : h ? `/api/hitl/${h[1]}/${enc(h[2])}` : "";
  const f = useQuery<{ text: string }>({ queryKey: ["teacher-file", url], queryFn: () => api(url), enabled: !!url, retry: false });
  return (
    <Modal wide title={path} onClose={onClose}
      footer={<><span className="soft">Read-only here. {h ? "Decide it in HITL." : "Act on it in its own screen (FIND, HUNT, JRNL…)."}</span>
        <span className="sp" /><button className="btn ghost" onClick={onClose}>Close</button></>}>
      {f.isLoading && <div className="muted">Opening…</div>}
      <Err e={f.error} />
      {f.data && <pre className="qa-pre" style={{ whiteSpace: "pre-wrap", maxHeight: "62vh", overflow: "auto" }}>{f.data.text}</pre>}
    </Modal>
  );
}

/** AGNT's teacher: a read-only agent you talk to about this session. One conversation per session; follow-ups resume it. */
export default function Teacher({ cur, preset, clearPreset }: { cur: string; preset: TeacherPreset | null; clearPreset: () => void }) {
  const { flash, ask } = useHunt();
  const qc = useQueryClient();
  const [q, setQ] = useState("");
  const [busy, setBusy] = useState(false);
  const [sec, setSec] = useState<string | null>(null);
  const [file, setFile] = useState<string | null>(null);
  const [saved, setSaved] = useState<Record<string, boolean>>(() => {
    try { return JSON.parse(sessionStorage.getItem("teacher-saved") || "{}"); } catch { return {}; }
  });
  const savedKey = (t: Turn) => `${cur}:${t.ts}`;
  const scroller = useRef<HTMLDivElement>(null);
  const stick = useRef(true);

  const info = useQuery<Info>({ queryKey: ["teacher-info", cur], queryFn: () => api(`/api/sessions/${cur}/teacher/info`), staleTime: 15_000 });
  const th = useQuery<Thread>({ queryKey: ["teacher", cur], queryFn: () => api(`/api/sessions/${cur}/teacher`),
    refetchInterval: (query) => (query.state.data?.running ? 400 : false) });
  const turns = th.data?.turns || [];
  const running = !!th.data?.running;
  const last = turns[turns.length - 1];

  useEffect(() => {
    const el = scroller.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [turns.length, last?.a, last?.state, last?.steps?.length]);
  // when an answer ends, what the teacher can see may have changed (the conversation's cost, new exports)
  useEffect(() => { if (last && last.state !== "running") qc.invalidateQueries({ queryKey: ["teacher-info", cur] }); }, [last?.state, cur, qc]);

  const send = async (text: string) => {
    const question = text.trim();
    if (!question || running || busy) return;
    setBusy(true);
    try {
      await api(`/api/sessions/${cur}/teacher`, { body: { q: question } });
      setQ("");
      stick.current = true;
      await qc.invalidateQueries({ queryKey: ["teacher", cur] });
    } catch (e: any) { flash(e.message, true); }
    finally { setBusy(false); }
  };
  useEffect(() => {
    if (!preset) return;
    if (preset.send && !running) send(preset.q); else setQ(preset.q);
    clearPreset();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [preset]);

  const stop = async () => {
    try { await api(`/api/sessions/${cur}/teacher/stop`, { method: "POST" }); qc.invalidateQueries({ queryKey: ["teacher", cur] }); }
    catch (e: any) { flash(e.message, true); }
  };
  const fresh = async () => {
    const ok = await ask({ title: "Start a new conversation with the teacher?", ok: "New conversation",
      body: <p>It forgets this conversation (kept in <code>80-terminal/.run/teach/{cur}/history/</code>). The next question starts again from a fresh briefing.</p> });
    if (!ok) return;
    try { await api(`/api/sessions/${cur}/teacher/new`, { method: "POST" }); qc.invalidateQueries({ queryKey: ["teacher", cur] }); flash("New conversation"); }
    catch (e: any) { flash(e.message, true); }
  };
  const save = async (t: Turn) => {
    try {
      await api(`/api/sessions/${cur}/journal`, { body: { text: journalText(t), who: "teacher" } });
      setSaved((s) => {
        const n = { ...s, [savedKey(t)]: true };
        try { sessionStorage.setItem("teacher-saved", JSON.stringify(n)); } catch { /* storage off: remembered for this visit only */ }
        return n;
      });
      flash("Saved to notes/journal.md");
      qc.invalidateQueries({ queryKey: ["t", cur] });
    } catch (e: any) { flash(e.message, true); }
  };

  const d = info.data;
  const noClaude = d && !d.claude;
  const conv = d?.runs.filter((r) => r.conversation).length ?? 0;
  return (
    <div className="col qa" style={{ flex: 1, minHeight: 0 }}>
      <div className="soft">
        Ask about what the agents did on <b>{cur}</b>: what they found, why, where the evidence is, and how to check it yourself.
        It only reads files (no shell, no network, it writes nothing), so it's safe while agents run or STOP is on.
      </div>
      {d && (
        <div className="row" style={{ alignItems: "baseline", flexWrap: "nowrap" }}>
        <div className="muted" style={{ flex: 1 }} title="Built from the session's files by HUNT, free. The agents' conversations are exported with secrets masked; agents themselves can't read them.">
          It sees {d.runs.length} agent run{d.runs.length === 1 ? "" : "s"} ({conv} with the full conversation: every command and what it returned, secrets masked),{" "}
          {d.counts["findings/candidates"] ?? 0} candidates, {d.counts["findings/refuted"] ?? 0} refuted, {d.counts["findings/validated"] ?? 0} validated,
          {" "}{d.counts.pending ?? 0} waiting in HITL, plus the notes, logs, HELM and the manual.
          {" "}{d.model || "Your Claude Code model"}{d.effort ? `, ${d.effort} effort` : ""}{th.data?.cost ? ` · this conversation so far: ~$${th.data.cost.toFixed(2)}` : ""}.
        </div>
        {turns.length > 0 && <button className="btn ghost sm" disabled={running} onClick={fresh}>New conversation</button>}
        </div>
      )}
      <Err e={info.error || th.error} />
      {noClaude && <div className="note red">The <code>claude</code> command isn't on PATH, so the teacher can't answer. Set <code>claude_bin</code> in 80-terminal/config.json.</div>}

      <div className="qa-log" ref={scroller} style={{ minHeight: 200 }} onScroll={(e) => { const el = e.currentTarget; stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40; }}>
        {turns.length === 0 && (
          <div className="qa-empty">
            <p className="prose" style={{ margin: 0 }}>The teacher reads this session for you: every agent run (what each one sent and got back),
              the candidates and the validator's verdicts, your HITL requests, the journal, the hunt list, the logs and HELM.
              Each question uses tokens. The first one also gets a short briefing HUNT builds for free; follow-ups continue the same
              conversation, so it remembers what it already read.</p>
            <div className="qa-ex">{EXAMPLES.map((x) => <button key={x} className="btn ghost" disabled={!!noClaude} onClick={() => send(x)}>{x}</button>)}</div>
          </div>
        )}
        {turns.map((t, i) => {
          const steps = t.steps || [];
          const reads = steps.filter((s) => /^(Read|Grep|Glob) /.test(s));
          return (
            <div key={i} className="qa-turn">
              <div className="qa-q"><span className="qa-who">YOU</span><span className="qa-text">{t.q}</span></div>
              <div className="qa-a">
                <span className="qa-who">TEACH</span>
                <div className="qa-text">
                  {t.a ? <Md text={t.a} open={setSec} file={setFile} /> : t.state === "running" ? <span className="muted">{doing(steps)}</span> : null}
                  {t.state === "running" && t.a && <span className="qa-caret" aria-hidden="true">▌</span>}
                  {t.state === "running" && t.a && steps.length > 0 && <div className="muted qa-meta">{doing(steps)}</div>}
                  {t.state === "error" && <div className="note red">{t.err || "The teacher didn't answer."}</div>}
                  {t.state === "stopped" && <div className="yellow">Stopped.</div>}
                  {t.state !== "running" && (
                    <div className="row qa-meta" style={{ alignItems: "baseline" }}>
                      {meta(t) && <span className="muted">{meta(t)}</span>}
                      {reads.length > 0 && (
                        <details className="muted">
                          <summary>what it read ({reads.length})</summary>
                          <div className="col">{reads.map((s, k) => <code key={k} className="muted">{s}</code>)}</div>
                        </details>
                      )}
                      {t.state === "done" && <button className="btn ghost sm" disabled={!!saved[savedKey(t)]} onClick={() => save(t)}
                        title="Append this question and answer to notes/journal.md (the teacher never writes; you do)">{saved[savedKey(t)] ? "Saved to journal" : "Save to journal"}</button>}
                    </div>
                  )}
                </div>
              </div>
            </div>
          );
        })}
      </div>

      <div className="row qa-input">
        <textarea className="in" rows={2} value={q} spellCheck={false} aria-label="Question for the teacher"
          placeholder="Ask about the agents' work on this session. Enter sends, Shift+Enter adds a line."
          onChange={(e) => setQ(e.target.value)}
          onKeyDown={(e) => { if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) { e.preventDefault(); if (!noClaude) send(q); } }} />
        {running
          ? <button className="btn danger" onClick={stop}>Stop</button>
          : <button className="btn pri" disabled={!q.trim() || busy || !!noClaude} onClick={() => send(q)}
              title="Uses tokens: it reads the files it needs; follow-ups resume the same conversation">Ask the teacher</button>}
      </div>

      {sec && <SectionModal id={sec} onClose={() => setSec(null)} open={setSec} />}
      {file && <FileModal path={file} onClose={() => setFile(null)} />}
    </div>
  );
}
