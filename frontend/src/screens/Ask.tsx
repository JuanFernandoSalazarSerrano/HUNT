import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, enc } from "../api";
import { Markdown } from "../md";
import { Err, Modal, useHunt } from "../ui";

type Turn = { q: string; a: string; state: "running" | "done" | "error" | "stopped"; ts: number; secs?: number; model?: string;
              cost?: number; tokens_in?: number; cached?: number; tokens_out?: number; err?: string };
type Thread = { id: string; turns: Turn[]; running: boolean };
type Hit = { id: string; title: string; path: string; snippet: string };
type Info = { claude: string | null; model: string; effort: string; manual: { sections: number; chars: number; tokens_est: number; file: string } };

const EXAMPLES = ["How do I approve a T2 action?", "What does STOP stop, and what keeps running?", "How do I add my own pipeline?",
                  "What's the difference between a candidate and a finding?", "How do I get past a Cloudflare block with req?"];

/** ASK's and the teacher's answers: the same Markdown as every file view, plus [§id] links to the manual. */
export function Md({ text, open, file }: { text: string; open: (id: string) => void; file?: (path: string) => void }) {
  return <Markdown text={text} open={open} file={file} className="qa-md" />;
}

function meta(t: Turn): string {
  const bits = [t.model?.replace(/^claude-/, ""), t.secs != null ? `${t.secs} s` : "",
                typeof t.cost === "number" ? `~$${t.cost < 0.01 ? t.cost.toFixed(4) : t.cost.toFixed(2)}` : "",
                t.tokens_in ? `${Math.round(t.tokens_in / 1000)}k tokens in${t.cached ? `, ${Math.round(t.cached / 1000)}k from cache` : ""}` : ""];
  return bits.filter(Boolean).join(" · ");
}

/** One section of the manual in a dialog (ASK's [§id] links, and the teacher's). */
export function SectionModal({ id, onClose, open }: { id: string; onClose: () => void; open: (id: string) => void }) {
  const info = useQuery<Info>({ queryKey: ["ask-info"], queryFn: () => api("/api/ask/info"), staleTime: 60_000 });
  const section = useQuery<Hit & { text: string }>({ queryKey: ["ask-section", id], queryFn: () => api(`/api/ask/section?id=${enc(id)}`),
    staleTime: 60_000, retry: false });
  return (
    <Modal wide title={section.data ? `§ ${section.data.path}` : `§ ${id}`} onClose={onClose}
      footer={<>
        <span className="soft">From {info.data?.manual.file || "the manual"}. </span><span className="sp" />
        <button className="btn ghost" onClick={onClose}>Close</button>
      </>}>
      {section.isLoading && <div className="muted">Opening…</div>}
      <Err e={section.error} />
      {section.data && <div className="qa-section"><Md text={section.data.text} open={open} /></div>}
    </Modal>
  );
}

export default function Ask() {
  const { flash } = useHunt();
  const qc = useQueryClient();
  const [q, setQ] = useState("");
  const [dq, setDq] = useState("");
  const [sec, setSec] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const scroller = useRef<HTMLDivElement>(null);
  const stick = useRef(true);

  const info = useQuery<Info>({ queryKey: ["ask-info"], queryFn: () => api("/api/ask/info"), staleTime: 60_000 });
  const th = useQuery<Thread>({ queryKey: ["ask"], queryFn: () => api("/api/ask"),
    refetchInterval: (query) => (query.state.data?.running ? 400 : false) });
  const turns = th.data?.turns || [];
  const running = !!th.data?.running;

  useEffect(() => { const t = setTimeout(() => setDq(q.trim()), 250); return () => clearTimeout(t); }, [q]);
  const hits = useQuery<{ hits: Hit[] }>({ queryKey: ["ask-find", dq], queryFn: () => api(`/api/ask/find?q=${enc(dq)}`),
    enabled: dq.length >= 3, staleTime: 60_000, placeholderData: (p) => p });

  // follow the answer as it streams, unless you scrolled up to read something
  const last = turns[turns.length - 1];
  useEffect(() => {
    const el = scroller.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [turns.length, last?.a, last?.state]);

  const send = async (text: string) => {
    const question = text.trim();
    if (!question || running || busy) return;
    setBusy(true);
    try {
      await api("/api/ask", { body: { q: question } });
      setQ("");
      stick.current = true;
      await qc.invalidateQueries({ queryKey: ["ask"] });
    } catch (e: any) { flash(e.message, true); }
    finally { setBusy(false); }
  };
  const stop = async () => {
    try { await api("/api/ask/stop", { method: "POST" }); qc.invalidateQueries({ queryKey: ["ask"] }); }
    catch (e: any) { flash(e.message, true); }
  };
  const fresh = async () => {
    try { await api("/api/ask/new", { method: "POST" }); qc.invalidateQueries({ queryKey: ["ask"] }); flash("New conversation. The last one is kept in .run/ask/history/."); }
    catch (e: any) { flash(e.message, true); }
  };

  const noClaude = info.data && !info.data.claude;
  const m = info.data?.manual;
  const found = dq.length >= 3 ? hits.data?.hits || [] : [];
  return (
    <div className="col qa" style={{ height: "100%" }}>
      <div className="row">
        <span className="soft clip" title={m ? `${m.file}: ${m.sections} sections, about ${m.tokens_est.toLocaleString()} tokens` : ""}>
          Questions about HUNT, or anything. Claude answers from the manual{m ? ` (${m.sections} sections)` : ""} and sees nothing else: no files, no targets, no tools.
        </span>
        <span className="sp" />
        {turns.length > 0 && <button className="btn ghost" disabled={running} onClick={fresh} title="Start over: Claude forgets this conversation (it's kept in .run/ask/history/)">New conversation</button>}
      </div>
      <Err e={info.error || th.error} />
      {noClaude && <div className="note red">The <code>claude</code> command isn't on PATH, so Claude can't answer here. The manual search below still works, with no AI.</div>}

      <div className="qa-log" ref={scroller} onScroll={(e) => { const el = e.currentTarget; stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40; }}>
        {turns.length === 0 && (
          <div className="qa-empty">
            <p className="prose" style={{ margin: 0 }}>Ask how to do something in HUNT, what a screen or rule means, or any general question.
              While you type, the matching sections of the manual show up under the conversation: reading them is free and needs no AI.
              Pressing <b>Ask Claude</b> sends your question and the manual to Claude ({info.data?.model || "your Claude Code model"}, {info.data?.effort || "default"} effort), which uses tokens.</p>
            <div className="qa-ex">{EXAMPLES.map((x) => <button key={x} className="btn ghost" disabled={!!noClaude} onClick={() => send(x)}>{x}</button>)}</div>
          </div>
        )}
        {turns.map((t, i) => (
          <div key={i} className="qa-turn">
            <div className="qa-q"><span className="qa-who">YOU</span><span className="qa-text">{t.q}</span></div>
            <div className="qa-a">
              <span className="qa-who">ASK</span>
              <div className="qa-text">
                {t.a ? <Md text={t.a} open={setSec} /> : t.state === "running" ? <span className="muted">Reading the manual…</span> : null}
                {t.state === "running" && t.a && <span className="qa-caret" aria-hidden="true">▌</span>}
                {t.state === "error" && <div className="note red">{t.err || "Claude didn't answer."}</div>}
                {t.state === "stopped" && <div className="yellow">Stopped.</div>}
                {t.state !== "running" && meta(t) && <div className="muted qa-meta">{meta(t)}</div>}
              </div>
            </div>
          </div>
        ))}
      </div>

      {found.length > 0 && (
        <div className="qa-hits" aria-label="Manual sections that match">
          <span className="amber">From the manual, free:</span>
          {found.slice(0, 4).map((h) => (
            <a key={h.id} href="#" className="qa-hit" title={h.snippet} onClick={(e) => { e.preventDefault(); setSec(h.id); }}>§ {h.path}</a>
          ))}
        </div>
      )}
      {dq.length >= 3 && hits.data && !found.length && <div className="muted">No manual section matches "{dq}".</div>}

      <div className="row qa-input">
        <textarea className="in" rows={2} value={q} spellCheck={false} aria-label="Question"
          placeholder={noClaude ? "Search the manual: type a few words" : "Ask anything. Enter sends to Claude, Shift+Enter adds a line. Matching manual sections appear as you type."}
          onChange={(e) => setQ(e.target.value)}
          onKeyDown={(e) => { if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) { e.preventDefault(); if (!noClaude) send(q); } }} />
        {running
          ? <button className="btn danger" onClick={stop}>Stop</button>
          : <button className="btn pri" disabled={!q.trim() || busy || !!noClaude} onClick={() => send(q)} title="Uses tokens: about one manual's worth the first time, then mostly from cache">Ask Claude</button>}
      </div>

      {sec && <SectionModal id={sec} onClose={() => setSec(null)} open={setSec} />}
    </div>
  );
}
