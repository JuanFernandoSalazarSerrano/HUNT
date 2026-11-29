import { useCallback, useEffect, useRef, useState } from "react";
import { DESKTOP, api } from "../api";
import { useHunt } from "../ui";

/** PAINT: a deliberately tiny sketch board. Strokes are vectors, so undo and pane resizes are free. */
type Stroke = { c: string; w: number; e?: boolean; p: number[] }; // p = x0,y0,x1,y1,…

const INK: [string, string][] = [["#ffa028", "Amber"], ["#f4f4f4", "White"], ["#1fd56a", "Green"], ["#ff3b30", "Red"], ["#5ab4ff", "Blue"], ["#ffd200", "Yellow"]];
const SIZES: [number, string][] = [[2, "Fine"], [4, "Medium"], [10, "Thick"]];
const BG = "#000000";

const loadStrokes = (k: string): Stroke[] => { try { return JSON.parse(localStorage.getItem(k) || "[]"); } catch { return []; } };

function draw(ctx: CanvasRenderingContext2D, s: Stroke) {
  ctx.globalCompositeOperation = s.e ? "destination-out" : "source-over";
  ctx.strokeStyle = s.c; ctx.fillStyle = s.c; ctx.lineWidth = s.w; ctx.lineCap = "round"; ctx.lineJoin = "round";
  const p = s.p;
  if (p.length === 2) { ctx.beginPath(); ctx.arc(p[0], p[1], s.w / 2, 0, Math.PI * 2); ctx.fill(); return; }
  ctx.beginPath(); ctx.moveTo(p[0], p[1]);
  for (let i = 2; i < p.length - 2; i += 2) { // smooth through midpoints
    const mx = (p[i] + p[i + 2]) / 2, my = (p[i + 1] + p[i + 3]) / 2;
    ctx.quadraticCurveTo(p[i], p[i + 1], mx, my);
  }
  ctx.lineTo(p[p.length - 2], p[p.length - 1]); ctx.stroke();
}

export default function Paint() {
  const { cur, flash, ask } = useHunt();
  const key = `hunt.paint.${cur || "_"}`;
  const wrap = useRef<HTMLDivElement>(null);
  const cv = useRef<HTMLCanvasElement>(null);
  const [strokes, setStrokes] = useState<Stroke[]>(() => loadStrokes(key));
  const [ink, setInk] = useState(INK[0][0]);
  const [size, setSize] = useState(4);
  const [erase, setErase] = useState(false);
  const live = useRef<Stroke | null>(null);

  useEffect(() => { setStrokes(loadStrokes(key)); }, [key]);
  useEffect(() => { try { localStorage.setItem(key, JSON.stringify(strokes)); } catch { /* storage full: board still works */ } }, [key, strokes]);

  const redraw = useCallback(() => {
    const c = cv.current; if (!c) return;
    const ctx = c.getContext("2d")!; const r = window.devicePixelRatio || 1;
    ctx.setTransform(1, 0, 0, 1, 0, 0); ctx.clearRect(0, 0, c.width, c.height); ctx.setTransform(r, 0, 0, r, 0, 0);
    for (const s of strokes) draw(ctx, s);
    if (live.current) draw(ctx, live.current);
    ctx.globalCompositeOperation = "source-over";
  }, [strokes]);

  // keep the canvas the size of the pane (crisp on HiDPI), redraw on resize
  useEffect(() => {
    const w = wrap.current, c = cv.current; if (!w || !c) return;
    const fit = () => {
      const r = window.devicePixelRatio || 1;
      c.width = Math.max(1, Math.floor(w.clientWidth * r)); c.height = Math.max(1, Math.floor(w.clientHeight * r));
      c.style.width = w.clientWidth + "px"; c.style.height = w.clientHeight + "px";
      redraw();
    };
    const ro = new ResizeObserver(fit); ro.observe(w); fit();
    return () => ro.disconnect();
  }, [redraw]);

  const pt = (e: React.PointerEvent) => { const b = cv.current!.getBoundingClientRect(); return [Math.round(e.clientX - b.left), Math.round(e.clientY - b.top)]; };
  const down = (e: React.PointerEvent) => {
    if (e.button !== 0) return;
    try { cv.current!.setPointerCapture(e.pointerId); } catch { /* capture is a nicety */ }
    wrap.current?.focus();
    live.current = { c: ink, w: erase ? size * 4 : size, e: erase || undefined, p: pt(e) };
    redraw();
  };
  const move = (e: React.PointerEvent) => {
    if (!live.current) return;
    const [x, y] = pt(e); const p = live.current.p;
    if (Math.abs(p[p.length - 2] - x) + Math.abs(p[p.length - 1] - y) < 2) return;
    p.push(x, y); redraw();
  };
  const up = () => { if (live.current) { const s = live.current; live.current = null; setStrokes((a) => [...a, s]); } };

  const undo = () => setStrokes((a) => a.slice(0, -1));
  const clear = async () => {
    if (!strokes.length) return;
    if (await ask({ title: "Clear the board?", body: <p>This erases the whole sketch. Save it to the session first if you want to keep it.</p>, ok: "Clear board", danger: true })) setStrokes([]);
  };
  const png = () => { // black background, same size as the pane
    const c = cv.current!; const out = document.createElement("canvas"); out.width = c.width; out.height = c.height;
    const x = out.getContext("2d")!; x.fillStyle = BG; x.fillRect(0, 0, out.width, out.height); x.drawImage(c, 0, 0);
    return out.toDataURL("image/png");
  };
  const save = async () => {
    if (!strokes.length) { flash("The board is empty. Draw something first.", true); return; }
    if (!cur) { // no session: the desktop app saves to ~/Downloads, the browser downloads the file
      if (DESKTOP) {
        try { const r = await api("/api/downloads/sketch", { body: { png: png() } }); flash(`Sketch saved to ${r.path}.`); }
        catch (e: any) { flash(e.message, true); }
        return;
      }
      const a = document.createElement("a"); a.href = png(); a.download = `sketch_${Date.now()}.png`; a.click(); flash("Sketch downloaded."); return;
    }
    try { const r = await api(`/api/sessions/${cur}/sketch`, { body: { png: png() } }); flash(`Sketch saved to ${r.path}.`); }
    catch (e: any) { flash(e.message, true); }
  };

  const keys = (e: React.KeyboardEvent) => {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z") { e.preventDefault(); undo(); return; }
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.key === "e") setErase(true);
    else if (e.key === "p" || e.key === "b") setErase(false);
    else if (/^[1-6]$/.test(e.key)) { setInk(INK[+e.key - 1][0]); setErase(false); }
  };

  return (
    <div className="paint">
      <div className="paint-bar" role="toolbar" aria-label="Drawing tools">
        <span className="seg">
          <button className={!erase ? "on" : ""} onClick={() => setErase(false)} title="Pen (P)">Pen</button>
          <button className={erase ? "on" : ""} onClick={() => setErase(true)} title="Eraser (E)">Eraser</button>
        </span>
        <span className="seg">
          {INK.map(([c, n], i) => (
            <button key={c} className={"ink" + (ink === c && !erase ? " on" : "")} style={{ ["--ink" as any]: c }}
              onClick={() => { setInk(c); setErase(false); }} title={`${n} (${i + 1})`} aria-label={n} />
          ))}
        </span>
        <span className="seg">
          {SIZES.map(([w, n]) => (
            <button key={w} className={size === w ? "on" : ""} onClick={() => setSize(w)} title={n} aria-label={n}>
              <span className="dot" style={{ width: w + 2, height: w + 2 }} />
            </button>
          ))}
        </span>
        <button className="btn sm" onClick={undo} disabled={!strokes.length} title="Undo (Ctrl+Z)">Undo</button>
        <button className="btn sm danger" onClick={clear} disabled={!strokes.length}>Clear</button>
        <span className="sp" />
        <button className="btn sm pri" onClick={save} title={cur ? `Saves a PNG to 50-targets/${cur}/notes/sketches/` : DESKTOP ? "No session open: saves the PNG to ~/Downloads" : "No session open: downloads the PNG"}>
          {cur ? "Save to session" : "Download PNG"}
        </button>
      </div>
      <div ref={wrap} className={"paint-board" + (erase ? " erasing" : "")} tabIndex={0} onKeyDown={keys} aria-label="Sketch board">
        <canvas ref={cv} onPointerDown={down} onPointerMove={move} onPointerUp={up} onPointerCancel={up} />
        {!strokes.length && <div className="paint-hint">Draw anywhere. Keys: 1 to 6 pick a color, E erases, P is the pen, Ctrl+Z undoes.</div>}
      </div>
    </div>
  );
}
