import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ago, api, enc } from "../api";
import { MdInline, MdView } from "../md";
import { Err, Modal, NeedSession, useHunt, useT } from "../ui";
import { useFileViewer } from "../viewer";

const COLS: [string, string][] = [["candidates", "Candidates"], ["refuted", "Refuted by validator"], ["validated", "Validated"],
  ["rejected", "Rejected"], ["drafts", "Report drafts"], ["submitted", "Submitted"]];

export default function Find() {
  const { cur, flash, ask, go, setAgentPreset } = useHunt();
  const qc = useQueryClient();
  const d = useT<any>(cur, "findings", `/api/sessions/${cur}/findings`);
  const [open, setOpen] = useState<any>(null);
  const file = useQuery({ queryKey: ["t", cur, "file", open?.rel], queryFn: () => api(`/api/sessions/${cur}/file?path=${enc(open.rel)}`), enabled: !!open });
  const [openFile, viewer] = useFileViewer();
  if (!cur) return <NeedSession />;

  const move = async (it: any, to: string) => {
    let reason = "", lesson = "";
    if (to === "rejected") {
      const r = await ask({ title: `Reject ${it.file}?`, fields: [
        { name: "reason", label: "Reason: false positive, duplicate, N/A or out of scope", required: true },
        { name: "lesson", label: "Lesson, saved to 60-knowledge/lessons-learned so agents don't repeat it (optional)", textarea: true }], ok: "Reject finding", danger: true });
      if (!r) return; reason = r.reason; lesson = r.lesson;
    } else {
      const msg = to === "validated" ? <p>Only move it if <b>you</b> reproduced it yourself. The reporter agent drafts from validated/ only.</p>
                : <p>Mark the draft as submitted. Record the report ID in <code>70-reports/submissions.csv</code> afterwards.</p>;
      if (!(await ask({ title: to === "validated" ? "Mark as validated?" : "Mark as submitted?", body: msg, ok: to === "validated" ? "Mark validated" : "Mark submitted" }))) return;
    }
    try { const r = await api(`/api/sessions/${cur}/findings/move`, { body: { rel: it.rel, to, reason, lesson } }); flash(`→ ${r.to}${r.lesson ? " · lesson " + r.lesson : ""}`); setOpen(null); qc.invalidateQueries({ queryKey: ["t", cur] }); }
    catch (e: any) { flash(e.message, true); }
  };
  const actions = (col: string, it: any) => (
    <>
      {col === "candidates" && !it.verdict && <button className="btn pri sm" onClick={() => { setAgentPreset({ agent: "validator", file: it.path }); go("AGNT"); setOpen(null); }}>Run validator</button>}
      {(col === "candidates" || col === "refuted") && <button className="btn go sm" onClick={() => move(it, "validated")}>Mark validated</button>}
      {(col === "candidates" || col === "refuted" || col === "validated") && <button className="btn danger sm" onClick={() => move(it, "rejected")}>Reject</button>}
      {col === "validated" && <button className="btn pri sm" onClick={() => { setAgentPreset({ agent: "reporter", file: it.path }); go("AGNT"); setOpen(null); }}>Draft report</button>}
      {col === "drafts" && <button className="btn go sm" onClick={() => move(it, "submitted")}>Mark submitted</button>}
      {(col === "candidates" || col === "refuted" || col === "validated") && (
        <button className="btn sm" title="Open AGNT's teacher with this question filled in (you press Ask: it uses tokens)"
          onClick={() => { setAgentPreset({ agent: "teacher", q: `Explain \`${it.path}\`: what the agents claim, the evidence, what the validator said, and how I can reproduce it myself.` }); go("AGNT"); setOpen(null); }}>Ask the teacher</button>
      )}
    </>
  );
  const vcol = (v: string | null) => v === "SURVIVED" ? "green" : v === "REFUTED" ? "red" : v === "INCONCLUSIVE" ? "amber" : "muted";
  return (
    <div style={{ overflow: "auto", height: "100%" }}>
      <Err e={d.error} />
      <p className="prose" style={{ marginTop: 0 }}>Every candidate gets a validator verdict before it reaches you. Columns in yellow are moves only you make.</p>
      <div className="kanban">
        {COLS.map(([k, label]) => (
          <div key={k} className={"kcol" + (k === "validated" || k === "rejected" || k === "submitted" ? " human" : "")}>
            <div className="kh"><span>{label}</span><b>{d.data?.[k]?.length ?? 0}</b></div>
            {(d.data?.[k] || []).map((it: any) => (
              <div key={it.file} className="card" onClick={() => setOpen({ ...it, col: k })}>
                <div className="ct"><MdInline text={it.title} /></div>
                <div className="row" style={{ gap: 4 }}>
                  {it.class && <span className="tag">{it.class}</span>}
                  {it.severity && <span className="tag">{it.severity}</span>}
                  {k === "candidates" && <span className={"badge " + vcol(it.verdict)}>{it.verdict || "no verdict"}</span>}
                  <span className="muted">{ago(it.mtime)}</span>
                </div>
              </div>
            ))}
          </div>
        ))}
      </div>
      {open && (
        <Modal wide title={`${open.col} · ${open.file}`} onClose={() => setOpen(null)} footer={<>{actions(open.col, open)}<span className="sp" /><button className="btn ghost" onClick={() => setOpen(null)}>Close</button></>}>
          <div className="muted">{open.path}</div>
          {file.data ? <MdView text={file.data.text} base={`50-targets/${cur}/${open.rel}`} file={openFile} /> : <div className="muted">Opening…</div>}
        </Modal>
      )}
      {viewer}
    </div>
  );
}
