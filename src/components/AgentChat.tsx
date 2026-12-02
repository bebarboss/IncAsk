import { useCallback, useEffect, useRef, useState } from "react";
import {
  ChevronDown,
  ChevronUp,
  MessageSquare,
  Send,
  Sparkles,
} from "lucide-react";
import { th } from "../i18n/th";
import { api } from "../lib/api";
import type { ChatConfirmCard, ChatTurnPart, DocChatResult } from "../lib/types";
import { useAnalysisRun, useAnalysisRunning } from "./AnalysisRun";

/** confirm card ids `run-new:<table>` / `run-all:<table>` (see agent.rs confirm_card) */
function runTarget(id: string): { table: string; newRowsOnly: boolean } | null {
  const m = /^run-(new|all):(.*)$/.exec(id);
  if (!m) return null;
  return { table: m[2] || "t_incidents", newRowsOnly: m[1] === "new" };
}

export type AgentChatScope = "model" | "report";

interface Message {
  id: string;
  role: "user" | "assistant";
  text: string;
  parts?: ChatTurnPart[];
}

interface Props {
  scope: AgentChatScope;
  className?: string;
}

function formatTokens(n?: number) {
  if (n == null) return "—";
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}K`;
  return String(n);
}

function ConfirmCard({
  card,
  onConfirm,
  onCancel,
}: {
  card: ChatConfirmCard;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  return (
    <div className="agent-confirm" role="region" aria-label={card.title}>
      <div className="agent-confirm-head">
        <Sparkles size={16} strokeWidth={1.8} aria-hidden />
        <strong>{card.title}</strong>
      </div>
      <p className="muted agent-confirm-detail">{card.detail}</p>
      {(card.estimateTokens != null || card.estimateCost != null) && (
        <div className="agent-confirm-est">
          <span>
            โทเคนประมาณ {formatTokens(card.estimateTokens)}
            {card.estimateCost != null && ` · ~${card.estimateCost.toFixed(2)} บาท`}
          </span>
        </div>
      )}
      <div className="agent-confirm-actions">
        <button type="button" className="btn" onClick={onCancel}>
          {th.cancel}
        </button>
        <button type="button" className="btn btn-primary" onClick={onConfirm}>
          {th.chatConfirmRun}
        </button>
      </div>
    </div>
  );
}

function PartsView({ parts }: { parts: ChatTurnPart[] }) {
  return (
  <div className="agent-parts">
      {parts.map((p, i) => {
        if (p.type === "text" && p.text) {
          return <p key={i} className="agent-msg-text">{p.text}</p>;
        }
        if (p.type === "tool" && p.tool) {
          return (
            <div key={i} className="agent-tool" role="note">
              <span className="mono">{p.tool.name}</span>
              <span className="muted">{JSON.stringify(p.tool.args)}</span>
            </div>
          );
        }
        if (p.type === "confirm" && p.confirm) {
          return (
            <p key={i} className="muted agent-msg-text">
              {p.confirm.title} — รอการยืนยัน
            </p>
          );
        }
        return null;
      })}
    </div>
  );
}

export function AgentChat({ scope, className }: Props) {
  const [open, setOpen] = useState(true);
  const [input, setInput] = useState("");
  const [busy, setBusy] = useState(false);
  const [messages, setMessages] = useState<Message[]>([
    {
      id: "welcome",
      role: "assistant",
      text: scope === "model" ? th.chatModelWelcome : th.chatReportWelcome,
    },
  ]);
  const [pendingConfirm, setPendingConfirm] = useState<ChatConfirmCard | null>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  const scrollEnd = useCallback(() => {
    const el = listRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, []);

  useEffect(() => {
    scrollEnd();
  }, [messages, open, pendingConfirm, scrollEnd]);

  const startRun = useAnalysisRun();
  const running = useAnalysisRunning();
  const runFromChat = useCallback(async (table: string, newRowsOnly: boolean) => {
    const out = await startRun(table, newRowsOnly);
    if (!out) return;
    setMessages((m) => [
      ...m,
      { id: `done-${Date.now()}`, role: "assistant", text: out.message || th.chatAnalysisDone },
    ]);
  }, [startRun]);

  const applyResult = useCallback((result: DocChatResult) => {
    const text = result.parts.filter((p) => p.type === "text" && p.text).map((p) => p.text).join("\n");
    const confirm = result.parts.find((p) => p.type === "confirm")?.confirm ?? null;
    setMessages((m) => [
      ...m,
      {
        id: `a-${Date.now()}`,
        role: "assistant",
        text: text || th.chatNoReply,
        parts: result.parts,
      },
    ]);
    if (confirm) setPendingConfirm(confirm);
    // a confirmed run_analysis typed in chat ("ยืนยัน") comes back as a start marker
    const start = result.parts
      .map((p) => (p.type === "tool" && (p.tool?.name === "run_analysis" || p.tool?.name === "create_analysis")
        ? (p.tool.args as { startRun?: { table?: string; newRowsOnly?: boolean } } | undefined)?.startRun
        : undefined))
      .find(Boolean);
    if (start) void runFromChat(start.table || "t_incidents", start.newRowsOnly !== false);
  }, [runFromChat]);

  const messagesRef = useRef(messages);
  messagesRef.current = messages;
  const busyRef = useRef(busy);
  busyRef.current = busy;

  const sendText = useCallback(async (raw: string) => {
    const text = raw.trim();
    if (!text || busyRef.current) return;
    setInput("");
    setBusy(true);
    setPendingConfirm(null);
    setOpen(true);
    const history = messagesRef.current
      .filter((x) => x.id !== "welcome")
      .slice(-8)
      .map((x) => ({ role: x.role, text: x.text }));
    setMessages((m) => [...m, { id: `u-${Date.now()}`, role: "user", text }]);
    try {
      const result = scope === "model"
        ? await api.modelChat(text, history)
        : await api.reportChat(text, history);
      applyResult(result);
    } catch (e) {
      setMessages((prev) => [
        ...prev,
        { id: `err-${Date.now()}`, role: "assistant", text: e instanceof Object && "message" in e ? String((e as { message: string }).message) : String(e) },
      ]);
    } finally {
      setBusy(false);
    }
  }, [applyResult, scope]);

  const send = async () => {
    await sendText(input);
  };

  useEffect(() => {
    const onPrefill = (e: Event) => {
      const detail = (e as CustomEvent<{ scope?: string; text?: string; send?: boolean }>).detail;
      if (!detail || (detail.scope && detail.scope !== scope)) return;
      const text = detail.text?.trim();
      if (!text) return;
      setOpen(true);
      if (detail.send) {
        void sendText(text);
      } else {
        setInput(text);
        window.setTimeout(() => inputRef.current?.focus(), 0);
      }
    };
    window.addEventListener("incask:agent-prefill", onPrefill);
    return () => window.removeEventListener("incask:agent-prefill", onPrefill);
  }, [scope, sendText]);

  const onConfirmRun = async () => {
    if (!pendingConfirm) return;
    const card = pendingConfirm;
    setPendingConfirm(null);
    const target = runTarget(card.id);
    if (!target) {
      // create/update analysis, summarize …: the agent runs its pending tool on "ยืนยัน"
      await sendText("ยืนยัน");
      return;
    }
    setBusy(true);
    try {
      await runFromChat(target.table, target.newRowsOnly);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className={`agent-chat ${open ? "open" : "collapsed"} ${busy || running ? "thinking" : ""} ${className ?? ""}`.replace(/\s+/g, " ").trim()}>
      <div className="agent-chat-bar">
        <button
          type="button"
          className="agent-chat-toggle"
          aria-expanded={open}
          aria-label={open ? th.chatCollapse : th.chatExpand}
          onClick={() => setOpen((v) => !v)}
        >
          <MessageSquare size={18} strokeWidth={1.8} aria-hidden />
          <span>{scope === "model" ? th.chatModelTitle : th.chatReportTitle}</span>
          {open ? <ChevronDown size={16} strokeWidth={1.8} /> : <ChevronUp size={16} strokeWidth={1.8} />}
        </button>
      </div>
      {open && (
        <div className="agent-chat-body">
          <div className="agent-chat-msgs" ref={listRef}>
            {messages.map((m) => (
              <div key={m.id} className={`agent-msg ${m.role}`}>
                {m.parts ? <PartsView parts={m.parts} /> : <p className="agent-msg-text">{m.text}</p>}
              </div>
            ))}
            {pendingConfirm && (
              <ConfirmCard
                card={pendingConfirm}
                onConfirm={onConfirmRun}
                onCancel={() => setPendingConfirm(null)}
              />
            )}
          </div>
          <div className="agent-chat-input-row">
            <input
              ref={inputRef}
              className="agent-chat-input"
              value={input}
              placeholder={th.chatPlaceholder}
              aria-label={th.chatPlaceholder}
              disabled={busy}
              onChange={(e) => setInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.shiftKey) {
                  e.preventDefault();
                  void send();
                }
              }}
            />
            <button
              type="button"
              className="btn btn-primary icon-btn"
              aria-label={th.chatSend}
              disabled={busy || !input.trim()}
              onClick={() => void send()}
            >
              <Send size={18} strokeWidth={1.8} />
            </button>
          </div>
        </div>
      )}
    </div>
  );
}