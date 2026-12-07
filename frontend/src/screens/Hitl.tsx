import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ago, api, enc } from "../api";
import { MdInline, MdView } from "../md";
import { Err, Tabs, useHunt } from "../ui";
import { useFileViewer } from "../viewer";

export default function Hitl() {
  const { cur, flash, ask } = useHunt();
  const qc = useQueryClient();
  const [box, setBox] = useState("pending");
  const [only, setOnly] = useState(false);
  const [sel, setSel] = useState<string | null>(null);
  const l = useQuery({ queryKey: ["hitl", only ? cur : null], queryFn: () => api(`/api/hitl${only && cur ? `?target=${cur}` : ""}`) });
  const items: any[] = l.data?.[box] || [];
  const f = useQuery({ queryKey: ["hitl", "file", box, sel], queryFn: () => api(`/api/hitl/${box}/${enc(sel!)}`), enabled: !!sel });
  const root = useRef<HTMLDivElement>(null);
  const [openFile, viewer] = useFileViewer();
  const [cond, setCond] = useState("");
  const [exp, setExp] = useState("24");
  useEffect(() => { setCond(""); setExp("24"); }, [sel]);
  useEffect(() => { if (sel && !items.some((i) => i.name === sel)) setSel(items[0]?.name || null); else if (!sel && items.length) setSel(items[0].name); }, [items, sel]);

  const decide = async (decision: "approve" | "reject") => {
    if (!sel) return;
    const r0 = items.find((i) => i.name === sel);
    if (r0?.blank) { flash("This request is still the blank template: the agent is writing it. Wait until it's filled in, then decide.", true); return; }
    const earlier: string[] = r0?.decided || [];
    const replaces = earlier.length ? <p className="red">An earlier version with this name is already in {earlier.map((b) => `00-hitl/${b}/`).join(" and ")}. Deciding now replaces it: the old file moves to <code>00-hitl/.superseded/</code>, so req and agents stop using it.</p> : null;
    let reason = "";
    if (decision === "reject") {
      const r = await ask({ title: "Reject this request?", fields: [{ name: "reason", label: "Why. The agent reads this and may propose another approach.", textarea: true, required: true }], ok: "Reject request", danger: true, body: replaces });
      if (!r) return; reason = r.reason;
    } else {
      const r = await ask({ title: "Approve this request?", body: <><p>The agent may run <b>exactly</b> what the file says{cond ? <>, with your conditions: <i>{cond}</i></> : null}, for {exp} hours. A different command, host list or rate needs a new request.</p>{replaces}</>, ok: "Approve request" });
      if (!r) return;
    }
    try {
      const res = await api("/api/hitl/decide", { body: { name: sel, decision, conditions: cond, expires_h: Number(exp) || 24, reason, replace: earlier.length > 0 } });
      flash(`${decision === "approve" ? "approved" : "rejected"} → ${res.to}`); setSel(null);
      qc.invalidateQueries({ queryKey: ["hitl"] }); qc.invalidateQueries({ queryKey: ["state"] });
    } catch (e: any) { flash(e.message, true); }
  };

  useEffect(() => {
    if (box !== "pending") return;
    const k = (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement)?.tagName;
      if (["INPUT", "TEXTAREA", "SELECT"].includes(tag) || document.querySelector(".modal")) return;
      // only the HITL pane you are working in (the focused pane) answers A / R, never a key typed elsewhere
      if (!root.current?.closest(".pane.focus")) return;
      if (e.key === "a" || e.key === "A") { e.preventDefault(); decide("approve"); }
      if (e.key === "r" || e.key === "R") { e.preventDefault(); decide("reject"); }
    };
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  });

  const it = items.find((i) => i.name === sel);
  return (
    <div className="col" style={{ height: "100%" }} ref={root} data-hitl="1">
      <div className="row">
        <Tabs tabs={[["pending", `pending ${l.data?.pending?.length ?? ""}`], ["approved", "approved"], ["rejected", "rejected"]]} on={box} set={(b) => { setBox(b); setSel(null); }} />
        <span className="sp" />
        {cur && <label className="chk"><input type="checkbox" checked={only} onChange={(e) => setOnly(e.target.checked)} />only {cur}</label>}
      </div>
      <Err e={l.error} />
      <div style={{ display: "grid", gridTemplateColumns: "minmax(220px, 1fr) 2fr", gap: 8, flex: 1, minHeight: 0 }}>
        <div style={{ overflow: "auto", borderRight: "1px solid var(--rule)" }}>
          {items.map((i) => (
            <div key={i.name} className={"card" + (i.name === sel ? " sel" : "")} style={i.name === sel ? { borderColor: "var(--amber)" } : undefined} onClick={() => setSel(i.name)}>
              <div className="ct"><span className={i.type === "action" ? "amber" : i.type === "finding" ? "green" : "cyan"}>{i.type.toUpperCase()}</span> {i.slug}</div>
              <div className="muted">{i.target} · {ago(i.mtime)} ago{i.expired ? <span className="red"> · EXPIRED</span> : ""}{i.blank ? <span className="amber"> · being written</span> : ""}{i.decided?.length ? <span className="red"> · decided before</span> : ""}</div>
            </div>
          ))}
          {!items.length && <div className="muted" style={{ padding: 6 }}>{box === "pending" ? "Nothing is waiting on you. Agents put approval requests and questions here." : "Nothing here yet."}</div>}
        </div>
        <div className="col" style={{ overflow: "auto", minHeight: 0 }}>
          {it && <>
            <div className="row"><b className="amber"><MdInline text={it.title} /></b><span className="sp" /><span className="muted">00-hitl/{box}/{it.name}</span></div>
            {box === "pending" && (
              <div className="row" style={{ position: "sticky", top: 0, background: "var(--screen)", paddingBottom: 4 }}>
                <input className="in" style={{ flex: 1 }} placeholder="Conditions, like: max 2 req/s, only api.acme.com" value={cond} onChange={(e) => setCond(e.target.value)} />
                <label className="row muted">expires<input className="in" style={{ width: 50 }} value={exp} onChange={(e) => setExp(e.target.value.replace(/\D/g, ""))} />h</label>
                <button className="btn go" disabled={it.blank} onClick={() => decide("approve")}>Approve (A)</button>
                <button className="btn danger" disabled={it.blank} onClick={() => decide("reject")}>Reject (R)</button>
              </div>
            )}
            {box === "pending" && it.blank && <div className="note ask">The agent is still writing this request: it's the blank template. Approve and Reject wait until it's filled in.</div>}
            {box === "pending" && it.decided?.length > 0 && <div className="note ask">An earlier version of this request, with the same name, is already in {it.decided.map((b: string) => `00-hitl/${b}/`).join(" and ")} (usually: it was decided before the agent finished writing it). Your decision here replaces it.</div>}
            {it.type === "action" && box === "pending" && <div className="note">This sends attack traffic (tier T2). Check the command, hosts, volume and rate before you approve.</div>}
            {f.data ? <MdView text={f.data.text} base={`00-hitl/${box}/${it.name}`} file={openFile} /> : <div className="muted">Opening…</div>}
          </>}
        </div>
      </div>
    </div>
  );
}
