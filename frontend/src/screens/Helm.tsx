import { useEffect, useMemo, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ago, api } from "../api";
import { MdView } from "../md";
import { Err, Modal, Tabs, useHunt } from "../ui";

const PLACEHOLDER = `Empty: agents skip HELM. Write plain steering, for example:

Focus on IDOR in the API this week. Skip recon on *.cdn.acme.com.
Report blocked hosts before anything else.

## Approvals
- param fuzzing with ffuf | api.acme.com | 2/s
- nuclei full templates | *.acme.com | 1/s`;

type Doc = { label: string; path: string; text: string; mtime: number | null; empty: boolean;
             approvals: any[]; history: { name: string; mtime: number }[] };

/** HELM files that apply right now: the global one + the open session's. */
export function useHelm(cur: string | null) {
  return useQuery({ queryKey: ["helm", cur || ""], queryFn: () => api(`/api/helm${cur ? `?target=${encodeURIComponent(cur)}` : ""}`) });
}

/** Approval lines that count (no problems), across the HELM files that apply. */
export function activeApprovals(d: any): number {
  return [d?.global, d?.session].reduce((n, x) => n + (x?.approvals || []).filter((a: any) => !a.problems.length).length, 0);
}

/** Lines in the `## Approvals` section, the way helm.py reads them (for the save question only). */
function approvalLines(text: string): string[] {
  const out: string[] = [];
  let inside = false;
  for (const line of text.split("\n")) {
    const h = line.match(/^(#{1,6})\s+(.*?)\s*#*\s*$/);
    if (h) { inside = h[1].length === 2 && h[2].trim().toLowerCase() === "approvals"; continue; }
    const s = line.trim();
    if (inside && /^[-*]\s+/.test(s)) out.push(s);
  }
  return out;
}

export default function Helm() {
  const { cur, flash, ask } = useHunt();
  const qc = useQueryClient();
  const h = useHelm(cur);
  const [tab, setTab] = useState("global");
  // what you're typing, and the disk text it started from (so a refetch never wipes unsaved edits)
  const [ed, setEd] = useState<Record<string, { text: string; base: string; for: string }>>({});
  const [view, setView] = useState<{ name: string; text: string; mtime: number } | null>(null);
  const which = tab === "session" && cur ? "session" : "global";
  const owner = (k: string) => (k === "session" ? cur || "" : "");

  useEffect(() => {
    if (!h.data) return;
    setEd((old) => {
      const next = { ...old };
      for (const k of ["global", "session"]) {
        const d: Doc | null = h.data[k];
        if (!d) continue;
        const e = old[k];
        if (!e || e.for !== owner(k) || e.text === e.base) next[k] = { text: d.text, base: d.text, for: owner(k) };
      }
      return next;
    });
  }, [h.data, cur]); // eslint-disable-line react-hooks/exhaustive-deps

  const doc: Doc | null = h.data?.[which] ?? null;
  const e = ed[which];
  const text = e && e.for === owner(which) ? e.text : doc?.text ?? "";
  const dirty = !!e && e.for === owner(which) && e.text !== e.base;
  const conflict = dirty && doc && doc.text !== e.base;
  const added = useMemo(() => {
    const before = new Set(approvalLines(doc?.text || ""));
    return approvalLines(text).filter((l) => !before.has(l));
  }, [text, doc?.text]);

  const save = async () => {
    const name = which === "global" ? "the global HELM" : `${cur}'s HELM`;
    const ok = await ask({
      title: `Save ${name}?`, ok: "Save HELM", danger: added.length > 0,
      body: (
        <div className="col">
          <p className="prose" style={{ margin: 0 }}>Every agent and AI run reads it first, from its next run on{which === "session" ? ` (when it works on ${cur})` : ""}. The old version is kept in <code>.helm-history/</code>.</p>
          {added.length > 0 && <>
            <p className="prose yellow" style={{ margin: 0 }}>This adds {added.length} approval line{added.length > 1 ? "s" : ""}. Agents will run {added.length > 1 ? "these T2 actions" : "this T2 action"} without asking, until you delete the line:</p>
            <pre className="note">{added.join("\n")}</pre>
          </>}
          {conflict && <div className="note red">The file changed on disk after you started editing. Saving replaces that version (it stays in the history).</div>}
        </div>
      ),
    });
    if (!ok) return;
    try {
      const r = await api("/api/helm", { method: "PUT", body: { scope: which, target: which === "session" ? cur : null, text } });
      qc.setQueryData(["helm", cur || ""], r);
      setEd((o) => ({ ...o, [which]: { text: r[which].text, base: r[which].text, for: owner(which) } }));
      qc.invalidateQueries({ queryKey: ["state"] });
      flash(r[which].empty ? "HELM saved empty: agents skip it." : "HELM saved. Agents read it from their next run.");
    } catch (err: any) { flash(err.message, true); }
  };
  const openOld = async (name: string) => {
    try {
      const v = await api<{ text: string; mtime: number }>(`/api/helm/history?scope=${which}&name=${encodeURIComponent(name)}${which === "session" ? `&target=${cur}` : ""}`);
      setView({ name, text: v.text, mtime: v.mtime });
    }
    catch (err: any) { flash(err.message, true); }
  };

  const ap: any[] = doc?.approvals || [];
  const other = which === "global" ? h.data?.session : h.data?.global;
  const otherN = (other?.approvals || []).filter((a: any) => !a.problems.length).length;
  return (
    <div className="col" style={{ height: "100%" }}>
      <Err e={h.error} />
      <div className="row">
        <Tabs tabs={[["global", "Global: every session"], ["session", cur ? `Session: ${cur}` : "Session: open one on HOME"]]} on={which} set={(k) => (k === "global" || cur) && setTab(k)} />
        <span className="sp" />
        {doc && <span className="soft clip" title={doc.path}>{doc.path}, {doc.mtime ? `saved ${ago(doc.mtime)} ago` : "not written yet"}</span>}
      </div>
      {h.data?.stop && <div className="note red">STOP is on. While it is, no HELM approval works: agents, pipelines and req are halted.</div>}
      <div className="grid2" style={{ flex: 1, minHeight: 0 }}>
        <div className="col" style={{ minHeight: 0 }}>
          <textarea className="in" style={{ flex: 1, minHeight: 260 }} value={text} spellCheck={false} placeholder={PLACEHOLDER} aria-label={`HELM text (${which})`}
            onChange={(ev) => setEd({ ...ed, [which]: { text: ev.target.value, base: e?.for === owner(which) ? e.base : doc?.text ?? "", for: owner(which) } })} />
          <div className="row">
            <button className="btn pri" disabled={!dirty} onClick={save}>Save HELM</button>
            {dirty && <button className="btn ghost" onClick={() => setEd({ ...ed, [which]: { text: doc?.text ?? "", base: doc?.text ?? "", for: owner(which) } })}>Discard changes</button>}
            {dirty && <span className="yellow">Unsaved changes{added.length ? `, ${added.length} new approval line${added.length > 1 ? "s" : ""}` : ""}</span>}
            {conflict && <span className="red">Changed on disk since you started</span>}
          </div>
        </div>
        <div className="col" style={{ minHeight: 0, overflow: "auto" }}>
          <h3>Approvals in this file</h3>
          {ap.length === 0
            ? <span className="soft">None. Agents ask in HITL for every T2 action{otherN ? `, except the ${otherN} approved in the ${which === "global" ? "session" : "global"} HELM` : ""}.</span>
            : <table className="t"><tbody>
              {ap.map((a) => (
                <tr key={a.n}>
                  <td className="soft">#{a.n}</td>
                  <td>
                    {a.problems.length
                      ? <><span className="red">Ignored: </span><span className="soft">{a.line}</span><div className="red">{a.problems.join("; ")}</div></>
                      : <><div>{a.what}</div><div>{a.hosts.map((x: string) => <span key={x} className="tag">{x === "scope" ? `scope of ${cur}` : x}</span>)}{a.rate ? <span className="soft"> at most {a.rate}/s</span> : <span className="soft"> program rate</span>}</div></>}
                  </td>
                  <td className="n soft" style={{ whiteSpace: "nowrap" }} title={new Date(a.since * 1000).toLocaleString()}>{a.problems.length ? "" : `for ${ago(a.since)}`}</td>
                </tr>
              ))}
            </tbody></table>}
          {which === "global" ? null : otherN > 0 && <span className="soft">The global HELM approves {otherN} more.</span>}
          <h3>Format</h3>
          <p className="prose" style={{ margin: 0 }}>Text outside <code>## Approvals</code> steers and never approves. Under it, one line per T2 action you allow:
            <code> - what | hosts | rate</code>. Hosts are comma-separated, <code>*.acme.com</code> means its subdomains{which === "session" ? <>, and <code>scope</code> means everything in {cur}'s scope</> : null}. A line stays valid until you delete it.</p>
          <h3>Never approved, whatever HELM says</h3>
          <ul className="prose" style={{ margin: 0, paddingLeft: 18 }}>
            <li>Out-of-scope hosts: scope-check still runs on every host and every redirect.</li>
            <li>T3 and Forbidden actions: submitting, contacting the program, real user data, DoS, takeovers.</li>
            <li>Anything while STOP exists, and anything <code>program.md</code> bans.</li>
          </ul>
          <h3>Old versions</h3>
          {doc?.history.length
            ? <table className="t"><tbody>{doc.history.map((v) => (
              <tr key={v.name} style={{ cursor: "pointer" }} onClick={() => openOld(v.name)}><td>{new Date(v.mtime * 1000).toLocaleString()}</td><td className="n soft">{ago(v.mtime)} ago</td></tr>
            ))}</tbody></table>
            : <span className="soft">None yet. Each save keeps the version it replaces.</span>}
        </div>
      </div>
      {view && (
        <Modal title={`HELM as of ${new Date(view.mtime * 1000).toLocaleString()}`} onClose={() => setView(null)}
          footer={<>
            <button className="btn" onClick={() => setView(null)}>Close</button>
            <button className="btn pri" onClick={() => { setEd({ ...ed, [which]: { text: view.text, base: e?.for === owner(which) ? e.base : doc?.text ?? "", for: owner(which) } }); setView(null); flash("Old version copied into the editor. Save to bring it back."); }}>Copy into the editor</button>
          </>}>
          {view.text.trim() ? <MdView text={view.text} className="md-scroll" /> : <div className="muted">(empty)</div>}
        </Modal>
      )}
    </div>
  );
}
