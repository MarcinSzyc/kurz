import { useEffect, useRef, useState } from "react";
import type { TerminalLine } from "../lib/api";

/** "0.4s", "12s", "2m 05s" */
function took(ms: number) {
  if (ms < 10_000) return `${(ms / 1000).toFixed(1)}s`;
  const s = Math.round(ms / 1000);
  return s < 60 ? `${s}s` : `${Math.floor(s / 60)}m ${String(s % 60).padStart(2, "0")}s`;
}

const time = (unix: number) => new Date(unix * 1000).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit", second: "2-digit" });

/** What Kurz does, as the shell commands that would do the same; under the tray. */
export function Terminal({ lines }: { lines: TerminalLine[] }) {
  const [open, setOpen] = useState(() => {
    try {
      return localStorage.getItem("kurz-terminal") !== "closed";
    } catch {
      return true;
    }
  });
  // Lines before this id are hidden by Clear; the log itself stays in the app.
  const [from, setFrom] = useState(0);
  const body = useRef<HTMLDivElement>(null);
  const shown = lines.filter((l) => l.id >= from);
  const running = shown.some((l) => l.status === "running");

  useEffect(() => {
    try {
      localStorage.setItem("kurz-terminal", open ? "open" : "closed");
    } catch {
      // Not saved; it still applies until the app closes.
    }
  }, [open]);

  // Follow the newest line, as a terminal does.
  useEffect(() => {
    const el = body.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [lines, open]);

  return (
    <section className="terminal">
      <header>
        <button className="terminal-title" onClick={() => setOpen(!open)} aria-expanded={open}>
          <i className={`terminal-dot ${running ? "busy" : ""}`} />
          Terminal
          <span className="muted">{open ? "▾" : "▸"}</span>
        </button>
        {open && shown.length > 0 && (
          <button className="link muted" onClick={() => setFrom((lines[lines.length - 1]?.id ?? 0) + 1)}>
            Clear
          </button>
        )}
      </header>
      {open && (
        <div className="terminal-body" ref={body}>
          {shown.length === 0 && <p className="terminal-empty"># What Kurz runs shows up here, as shell commands.</p>}
          {shown.map((l) => (
            <div key={l.id} className={`terminal-line ${l.status}`} title={time(l.at)}>
              <div className="terminal-cmd">
                <span className="terminal-prompt">$</span>
                <span className="terminal-text">{l.command}</span>
              </div>
              <div className="terminal-out">
                {l.status === "running" ? "…" : l.status === "ok" ? "✓" : "✗"} {l.detail ?? (l.status === "running" ? "running" : "")}
                {l.ms !== null && <span className="terminal-ms"> {took(l.ms)}</span>}
              </div>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}
