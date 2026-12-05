import React, { useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  AlertCircle,
  ArrowLeft,
  CalendarClock,
  Check,
  ChevronDown,
  Clock,
  ExternalLink,
  FolderGit2,
  Loader2,
  MessageSquare,
  Pencil,
  Play,
  Plus,
  Repeat,
  Search,
  Timer,
  Trash2,
  X,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";

/**
 * Supported M2 scheduled trigger kinds (strictly real runtime triggers:
 * Cron, fixed Interval, and One-shot timestamp).
 */
export type ScheduledTriggerSpec =
  | { kind: "cron"; expr: string }
  | { kind: "interval"; every_ms: number }
  | { kind: "once"; run_at_ms: number };

export type ScheduledTaskRunStatus = "idle" | "running" | "succeeded" | "failed";

export interface ScheduledTaskViewItem {
  task_id: string;
  title: string;
  prompt: string;
  project_id: string | null;
  session_id: string | null;
  trigger: ScheduledTriggerSpec;
  enabled: boolean;
  next_run_at_ms?: number | null;
  last_run_at_ms?: number | null;
  last_run_status?: ScheduledTaskRunStatus | null;
  last_error?: string | null;
  last_session_id?: string | null;
}

export interface ScheduledTaskDraftPayload {
  task_id?: string;
  title: string;
  prompt: string;
  project_id: string | null;
  session_id: string | null;
  trigger: ScheduledTriggerSpec;
  enabled: boolean;
}

export interface ScheduledTaskProjectOption {
  project_id: string;
  name: string;
  root_path?: string;
}

export interface ScheduledTaskSessionOption {
  session_id: string;
  project_id: string;
  title: string;
}

export interface ScheduledTasksViewProps {
  open?: boolean;
  variant?: "modal" | "page";
  dict: Dictionary;
  tasks: ScheduledTaskViewItem[];
  projects: ScheduledTaskProjectOption[];
  sessions: ScheduledTaskSessionOption[];
  initialProjectId?: string | null;
  onClose: () => void;
  onSaveTask: (payload: ScheduledTaskDraftPayload) => Promise<void> | void;
  onToggleTask: (taskId: string, enabled: boolean) => Promise<void> | void;
  onRunTaskNow: (taskId: string) => Promise<void> | void;
  onDeleteTask: (taskId: string) => Promise<void> | void;
  onOpenSession?: (sessionId: string) => void;
}

type StatusFilterKind = "all" | "enabled" | "paused" | "failed";

interface InlineSelectOption {
  value: string;
  label: string;
  desc?: string;
}

interface InlineGlassSelectProps {
  value: string;
  options: InlineSelectOption[];
  ariaLabel: string;
  compact?: boolean;
  onChange: (value: string) => void;
}

const InlineGlassSelect: React.FC<InlineGlassSelectProps> = ({
  value,
  options,
  ariaLabel,
  compact = false,
  onChange,
}) => {
  const [open, setOpen] = useState(false);
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const menuRef = useRef<HTMLDivElement | null>(null);
  const [menuPos, setMenuPos] = useState<{ top: number; left: number; width: number }>({
    top: 0,
    left: 0,
    width: 220,
  });

  const selected = options.find((opt) => opt.value === value) ?? options[0];

  useEffect(() => {
    if (!open) return;
    const updatePosition = () => {
      const rect = triggerRef.current?.getBoundingClientRect();
      if (!rect) return;
      const maxWidth = Math.max(rect.width, 200);
      const left = Math.min(rect.left, Math.max(8, window.innerWidth - maxWidth - 12));
      const estimatedH = Math.min(260, options.length * 36 + 12);
      const fitsBelow = rect.bottom + 6 + estimatedH < window.innerHeight - 12;
      const top = fitsBelow ? rect.bottom + 6 : Math.max(12, rect.top - estimatedH - 6);
      setMenuPos({ top, left, width: maxWidth });
    };
    updatePosition();

    const onPointerDown = (ev: MouseEvent) => {
      const target = ev.target as Node | null;
      if (
        target &&
        !triggerRef.current?.contains(target) &&
        !menuRef.current?.contains(target)
      ) {
        setOpen(false);
      }
    };
    const onKeyDown = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") setOpen(false);
    };

    window.addEventListener("resize", updatePosition);
    window.addEventListener("scroll", updatePosition, true);
    document.addEventListener("mousedown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("resize", updatePosition);
      window.removeEventListener("scroll", updatePosition, true);
      document.removeEventListener("mousedown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [open, options.length]);

  const menuEl =
    open && typeof document !== "undefined"
      ? createPortal(
          <div
            ref={menuRef}
            className="nx-glass-select-menu"
            role="listbox"
            aria-label={ariaLabel}
            style={{
              top: `${menuPos.top}px`,
              left: `${menuPos.left}px`,
              minWidth: `${menuPos.width}px`,
            }}
          >
            {options.map((opt) => {
              const isSelected = opt.value === value;
              return (
                <button
                  key={opt.value}
                  type="button"
                  role="option"
                  aria-selected={isSelected}
                  className={`nx-glass-select-option ${isSelected ? "is-selected" : ""}`}
                  onClick={() => {
                    onChange(opt.value);
                    setOpen(false);
                  }}
                >
                  <span className="nx-glass-select-option-body">
                    <span className="nx-glass-select-option-label">{opt.label}</span>
                    {opt.desc && <span className="nx-glass-select-option-desc">{opt.desc}</span>}
                  </span>
                  {isSelected && (
                    <Check
                      size={13}
                      strokeWidth={2.2}
                      className="nx-glass-select-option-check"
                      aria-hidden="true"
                    />
                  )}
                </button>
              );
            })}
          </div>,
          document.body
        )
      : null;

  return (
    <div className={`nx-glass-select-wrap is-full ${compact ? "is-compact" : ""}`}>
      <button
        ref={triggerRef}
        type="button"
        className={`nx-glass-select-trigger ${open ? "is-open" : ""}`}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-label={ariaLabel}
        onClick={() => setOpen((prev) => !prev)}
      >
        <span className="nx-glass-select-label">{selected?.label ?? "—"}</span>
        <ChevronDown
          size={14}
          strokeWidth={2}
          className={`nx-glass-select-chevron ${open ? "is-open" : ""}`}
          aria-hidden="true"
        />
      </button>
      {menuEl}
    </div>
  );
};

function formatDateTime(ms: number | null | undefined): string {
  if (!ms || !Number.isFinite(ms)) return "—";
  try {
    const d = new Date(ms);
    const pad = (n: number) => String(n).padStart(2, "0");
    return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(
      d.getHours()
    )}:${pad(d.getMinutes())}`;
  } catch {
    return "—";
  }
}

function toDatetimeLocalValue(ms: number): string {
  const d = new Date(ms);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(
    d.getHours()
  )}:${pad(d.getMinutes())}`;
}

function formatIntervalHuman(everyMs: number): string {
  const sec = Math.max(1, Math.round(everyMs / 1000));
  if (sec % 86400 === 0) return `${sec / 86400}d`;
  if (sec % 3600 === 0) return `${sec / 3600}h`;
  if (sec % 60 === 0) return `${sec / 60}m`;
  return `${sec}s`;
}

export const ScheduledTasksView: React.FC<ScheduledTasksViewProps> = ({
  open = true,
  variant = "modal",
  dict,
  tasks,
  projects,
  sessions,
  initialProjectId = null,
  onClose,
  onSaveTask,
  onToggleTask,
  onRunTaskNow,
  onDeleteTask,
  onOpenSession,
}) => {
  const [selectedProjectId, setSelectedProjectId] = useState<string>(initialProjectId ?? "all");
  const [selectedSessionId, setSelectedSessionId] = useState<string>("all");
  const [statusFilter, setStatusFilter] = useState<StatusFilterKind>("all");
  const [searchQuery, setSearchQuery] = useState("");
  const [runningTaskIds, setRunningTaskIds] = useState<Record<string, boolean>>({});
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);

  // Create / Edit Form state
  const [formOpen, setFormOpen] = useState(false);
  const [editingTaskId, setEditingTaskId] = useState<string | null>(null);
  const [draftTitle, setDraftTitle] = useState("");
  const [draftProjectId, setDraftProjectId] = useState<string>(
    initialProjectId ?? projects[0]?.project_id ?? ""
  );
  const [draftSessionId, setDraftSessionId] = useState<string>("");
  const [draftTriggerKind, setDraftTriggerKind] = useState<"cron" | "interval" | "once">("cron");
  const [draftCronExpr, setDraftCronExpr] = useState("0 9 * * *");
  const [draftIntervalSec, setDraftIntervalSec] = useState("300");
  const [draftOnceAt, setDraftOnceAt] = useState(() =>
    toDatetimeLocalValue(Date.now() + 30 * 60 * 1000)
  );
  const [draftPrompt, setDraftPrompt] = useState("");
  const [draftEnabled, setDraftEnabled] = useState(true);
  const [formError, setFormError] = useState<string | null>(null);
  const [savingForm, setSavingForm] = useState(false);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (formOpen) {
          setFormOpen(false);
        } else {
          onClose();
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, formOpen, onClose]);

  useEffect(() => {
    setSelectedSessionId("all");
  }, [selectedProjectId]);

  const projectMap = useMemo(() => {
    const map = new Map<string, ScheduledTaskProjectOption>();
    for (const p of projects) map.set(p.project_id, p);
    return map;
  }, [projects]);

  const sessionMap = useMemo(() => {
    const map = new Map<string, ScheduledTaskSessionOption>();
    for (const s of sessions) map.set(s.session_id, s);
    return map;
  }, [sessions]);

  const projectTaskCounts = useMemo(() => {
    const counts = new Map<string, number>();
    for (const t of tasks) {
      if (t.project_id) {
        counts.set(t.project_id, (counts.get(t.project_id) ?? 0) + 1);
      }
    }
    return counts;
  }, [tasks]);

  const availableFilterSessions = useMemo(() => {
    if (selectedProjectId === "all") return sessions;
    return sessions.filter((s) => s.project_id === selectedProjectId);
  }, [sessions, selectedProjectId]);

  const availableFormSessions = useMemo(() => {
    if (!draftProjectId) return sessions;
    return sessions.filter((s) => s.project_id === draftProjectId);
  }, [sessions, draftProjectId]);

  const filteredTasks = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    return tasks.filter((task) => {
      if (selectedProjectId !== "all" && task.project_id !== selectedProjectId) {
        return false;
      }
      if (selectedSessionId !== "all" && task.session_id !== selectedSessionId) {
        return false;
      }
      if (statusFilter === "enabled" && !task.enabled) return false;
      if (statusFilter === "paused" && task.enabled) return false;
      if (
        statusFilter === "failed" &&
        task.last_run_status !== "failed" &&
        !task.last_error
      ) {
        return false;
      }
      if (q) {
        const hay = `${task.title} ${task.prompt}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [tasks, selectedProjectId, selectedSessionId, statusFilter, searchQuery]);

  const enabledCount = useMemo(() => tasks.filter((t) => t.enabled).length, [tasks]);
  const failedCount = useMemo(
    () => tasks.filter((t) => t.last_run_status === "failed" || Boolean(t.last_error)).length,
    [tasks]
  );

  const cronPresets = useMemo(
    () => [
      { label: dict.scheduledTasksView.presetEvery5m, expr: "*/5 * * * *" },
      { label: dict.scheduledTasksView.presetEvery30m, expr: "*/30 * * * *" },
      { label: dict.scheduledTasksView.presetHourly, expr: "0 * * * *" },
      { label: dict.scheduledTasksView.presetDaily9, expr: "0 9 * * *" },
      { label: dict.scheduledTasksView.presetWeekday9, expr: "0 9 * * 1-5" },
      { label: dict.scheduledTasksView.presetMonday10, expr: "0 10 * * 1" },
    ],
    [dict]
  );

  if (!open) return null;

  const openCreateForm = () => {
    setEditingTaskId(null);
    setDraftTitle("");
    setDraftProjectId(
      selectedProjectId !== "all"
        ? selectedProjectId
        : (projects[0]?.project_id ?? "")
    );
    setDraftSessionId(selectedSessionId !== "all" ? selectedSessionId : "");
    setDraftTriggerKind("cron");
    setDraftCronExpr("0 9 * * *");
    setDraftIntervalSec("300");
    setDraftOnceAt(toDatetimeLocalValue(Date.now() + 30 * 60 * 1000));
    setDraftPrompt("");
    setDraftEnabled(true);
    setFormError(null);
    setFormOpen(true);
  };

  const openEditForm = (task: ScheduledTaskViewItem) => {
    setEditingTaskId(task.task_id);
    setDraftTitle(task.title);
    setDraftProjectId(task.project_id ?? projects[0]?.project_id ?? "");
    setDraftSessionId(task.session_id ?? "");
    setDraftTriggerKind(task.trigger.kind);
    if (task.trigger.kind === "cron") {
      setDraftCronExpr(task.trigger.expr);
    } else if (task.trigger.kind === "interval") {
      setDraftIntervalSec(String(Math.max(10, Math.round(task.trigger.every_ms / 1000))));
    } else {
      setDraftOnceAt(toDatetimeLocalValue(task.trigger.run_at_ms));
    }
    setDraftPrompt(task.prompt);
    setDraftEnabled(task.enabled);
    setFormError(null);
    setFormOpen(true);
  };

  const handleSubmitForm = async (e: React.FormEvent) => {
    e.preventDefault();
    if (savingForm) return;
    const title = draftTitle.trim();
    const prompt = draftPrompt.trim();
    if (!title) {
      setFormError(dict.scheduledTasksView.errTitleRequired);
      return;
    }
    if (!prompt) {
      setFormError(dict.scheduledTasksView.errPromptRequired);
      return;
    }

    let trigger: ScheduledTriggerSpec;
    if (draftTriggerKind === "cron") {
      const expr = draftCronExpr.trim();
      if (!expr || expr.split(/\s+/).length < 5) {
        setFormError(dict.scheduledTasksView.errCronRequired);
        return;
      }
      trigger = { kind: "cron", expr };
    } else if (draftTriggerKind === "interval") {
      const sec = Number(draftIntervalSec);
      if (!Number.isFinite(sec) || sec < 10) {
        setFormError(dict.scheduledTasksView.errIntervalInvalid);
        return;
      }
      trigger = { kind: "interval", every_ms: Math.round(sec * 1000) };
    } else {
      const parsedMs = Date.parse(draftOnceAt);
      if (!Number.isFinite(parsedMs)) {
        setFormError(dict.scheduledTasksView.errOnceInvalid);
        return;
      }
      trigger = { kind: "once", run_at_ms: parsedMs };
    }

    setFormError(null);
    setSavingForm(true);
    try {
      await onSaveTask({
        task_id: editingTaskId ?? undefined,
        title,
        prompt,
        project_id: draftProjectId || null,
        session_id: draftSessionId || null,
        trigger,
        enabled: draftEnabled,
      });
      setFormOpen(false);
    } catch (err) {
      setFormError(err instanceof Error ? err.message : String(err));
    } finally {
      setSavingForm(false);
    }
  };

  const handleRunNow = async (taskId: string) => {
    if (runningTaskIds[taskId]) return;
    setRunningTaskIds((prev) => ({ ...prev, [taskId]: true }));
    try {
      await onRunTaskNow(taskId);
    } finally {
      setRunningTaskIds((prev) => {
        const next = { ...prev };
        delete next[taskId];
        return next;
      });
    }
  };

  const hasActiveFilters =
    selectedProjectId !== "all" ||
    selectedSessionId !== "all" ||
    statusFilter !== "all" ||
    searchQuery.trim().length > 0;

  const sessionFilterOptions: InlineSelectOption[] = [
    { value: "all", label: dict.scheduledTasksView.filterAllSessions },
    ...availableFilterSessions.map((s) => ({
      value: s.session_id,
      label: s.title,
    })),
  ];

  const formProjectOptions: InlineSelectOption[] = [
    ...projects.map((p) => ({
      value: p.project_id,
      label: p.name,
      desc: p.root_path,
    })),
    ...(projects.length === 0
      ? [{ value: "", label: dict.scheduledTasksView.unknownProject }]
      : []),
  ];

  const formSessionOptions: InlineSelectOption[] = [
    { value: "", label: dict.scheduledTasksView.fieldSessionNone },
    ...availableFormSessions.map((s) => ({
      value: s.session_id,
      label: s.title,
    })),
  ];

  const surface = (
    <div
      className={`nx-sched-view ${variant === "page" ? "is-page" : "is-modal"}`}
      role={variant === "modal" ? "dialog" : "region"}
      aria-modal={variant === "modal" ? "true" : undefined}
      {...axProps("nx-scheduled-tasks-view", dict.scheduledTasksView.dialogAria)}
    >
      {/* Header */}
      <header className="nx-sched-header">
        <div className="nx-sched-header-left">
          <button
            type="button"
            className="nx-secondary-btn nx-sched-back-btn"
            onClick={onClose}
            {...axProps("nx-sched-btn-back", dict.scheduledTasksView.backToChatBtn)}
          >
            <ArrowLeft size={14} strokeWidth={1.9} aria-hidden="true" />
            <span>{dict.scheduledTasksView.backToChatBtn}</span>
          </button>
          <div className="nx-sched-title-block">
            <div className="nx-sched-title-row">
              <CalendarClock size={17} strokeWidth={1.85} aria-hidden="true" />
              <h2 className="nx-sched-title">{dict.scheduledTasksView.title}</h2>
              <span className="nx-sched-summary-pill">
                {dict.scheduledTasksView.summaryCounts(tasks.length, enabledCount, failedCount)}
              </span>
            </div>
            <p className="nx-sched-subtitle">{dict.scheduledTasksView.subtitle}</p>
          </div>
        </div>

        <div className="nx-sched-header-actions">
          <button
            type="button"
            className="nx-primary-btn"
            onClick={openCreateForm}
            {...axProps("nx-sched-btn-new-task", dict.scheduledTasksView.newTaskBtn)}
          >
            <Plus size={14} strokeWidth={2} aria-hidden="true" />
            <span>{dict.scheduledTasksView.newTaskBtn}</span>
          </button>
          <button
            type="button"
            className="nx-icon-btn"
            onClick={onClose}
            {...axProps("nx-sched-btn-close", dict.scheduledTasksView.closeAria)}
          >
            <X size={16} strokeWidth={1.8} aria-hidden="true" />
          </button>
        </div>
      </header>

      {/* Multi-Dimensional Filter Bar */}
      <div className="nx-sched-filter-bar">
        {/* Project Chips */}
        <div className="nx-sched-filter-row">
          <span className="nx-sched-filter-label">{dict.scheduledTasksView.filterProjectLabel}</span>
          <div className="nx-sched-project-chips" role="tablist" aria-label={dict.scheduledTasksView.filterProjectLabel}>
            <button
              type="button"
              role="tab"
              aria-selected={selectedProjectId === "all"}
              className={`nx-sched-chip ${selectedProjectId === "all" ? "is-active" : ""}`}
              onClick={() => setSelectedProjectId("all")}
            >
              <span>{dict.scheduledTasksView.filterAllProjects}</span>
              <span className="nx-sched-chip-count">{tasks.length}</span>
            </button>
            {projects.map((project) => (
              <button
                key={project.project_id}
                type="button"
                role="tab"
                aria-selected={selectedProjectId === project.project_id}
                className={`nx-sched-chip ${
                  selectedProjectId === project.project_id ? "is-active" : ""
                }`}
                onClick={() => setSelectedProjectId(project.project_id)}
              >
                <FolderGit2 size={12} strokeWidth={1.8} aria-hidden="true" />
                <span>{project.name}</span>
                <span className="nx-sched-chip-count">
                  {projectTaskCounts.get(project.project_id) ?? 0}
                </span>
              </button>
            ))}
          </div>
        </div>

        {/* Session + Status + Search */}
        <div className="nx-sched-filter-controls">
          {availableFilterSessions.length > 0 && (
            <div className="nx-sched-session-filter">
              <InlineGlassSelect
                value={selectedSessionId}
                options={sessionFilterOptions}
                ariaLabel={dict.scheduledTasksView.filterSessionLabel}
                compact
                onChange={setSelectedSessionId}
              />
            </div>
          )}

          <div
            className="nx-sched-status-segments"
            role="tablist"
            aria-label={dict.scheduledTasksView.filterStatusLabel}
          >
            {(
              [
                ["all", dict.scheduledTasksView.statusAll],
                ["enabled", dict.scheduledTasksView.statusEnabled],
                ["paused", dict.scheduledTasksView.statusPaused],
                ["failed", dict.scheduledTasksView.statusFailed],
              ] as const
            ).map(([key, label]) => (
              <button
                key={key}
                type="button"
                role="tab"
                aria-selected={statusFilter === key}
                className={`nx-sched-segment-btn ${statusFilter === key ? "is-active" : ""} ${
                  key === "failed" && failedCount > 0 ? "has-errors" : ""
                }`}
                onClick={() => setStatusFilter(key)}
              >
                <span>{label}</span>
                {key === "failed" && failedCount > 0 && (
                  <span className="nx-sched-fail-dot">{failedCount}</span>
                )}
              </button>
            ))}
          </div>

          <label className="nx-sched-search-box">
            <Search size={13} strokeWidth={1.8} aria-hidden="true" />
            <input
              type="search"
              value={searchQuery}
              placeholder={dict.scheduledTasksView.searchPlaceholder}
              onChange={(e) => setSearchQuery(e.target.value)}
              {...axProps("nx-sched-input-search", dict.scheduledTasksView.searchAria)}
            />
          </label>
        </div>
      </div>

      {/* Main Content Area */}
      <div className="nx-sched-body">
        {/* Create / Edit Task Form */}
        {formOpen && (
          <form
            className="nx-sched-form-card"
            onSubmit={(e) => void handleSubmitForm(e)}
            {...axProps(
              "nx-sched-form-editor",
              editingTaskId
                ? dict.scheduledTasksView.editTaskTitle
                : dict.scheduledTasksView.createTaskTitle
            )}
          >
            <div className="nx-sched-form-head">
              <h3>
                {editingTaskId
                  ? dict.scheduledTasksView.editTaskTitle
                  : dict.scheduledTasksView.createTaskTitle}
              </h3>
              <button
                type="button"
                className="nx-icon-btn"
                onClick={() => setFormOpen(false)}
                aria-label={dict.scheduledTasksView.cancelBtn}
              >
                <X size={15} strokeWidth={1.8} aria-hidden="true" />
              </button>
            </div>

            {formError && (
              <div className="nx-sched-error-banner" role="alert">
                <AlertCircle size={14} strokeWidth={2} aria-hidden="true" />
                <span>{formError}</span>
              </div>
            )}

            <div className="nx-sched-form-grid">
              <div className="nx-sched-field is-span-2">
                <label className="nx-sched-field-label" htmlFor="nx-sched-field-title">
                  {dict.scheduledTasksView.fieldName}
                </label>
                <input
                  id="nx-sched-field-title"
                  type="text"
                  className="nx-text-input"
                  value={draftTitle}
                  placeholder={dict.scheduledTasksView.fieldNamePlaceholder}
                  onChange={(e) => setDraftTitle(e.target.value)}
                />
              </div>

              <div className="nx-sched-field">
                <span className="nx-sched-field-label">{dict.scheduledTasksView.fieldProject}</span>
                <InlineGlassSelect
                  value={draftProjectId}
                  options={formProjectOptions}
                  ariaLabel={dict.scheduledTasksView.fieldProject}
                  onChange={(nextProj) => {
                    setDraftProjectId(nextProj);
                    setDraftSessionId("");
                  }}
                />
              </div>

              <div className="nx-sched-field">
                <span className="nx-sched-field-label">{dict.scheduledTasksView.fieldSession}</span>
                <InlineGlassSelect
                  value={draftSessionId}
                  options={formSessionOptions}
                  ariaLabel={dict.scheduledTasksView.fieldSession}
                  onChange={setDraftSessionId}
                />
              </div>

              {/* Trigger Mode Selector: Strictly Cron / Interval / Once */}
              <div className="nx-sched-field is-span-2">
                <span className="nx-sched-field-label">
                  {dict.scheduledTasksView.fieldTriggerKind}
                </span>
                <div className="nx-sched-trigger-modes" role="radiogroup">
                  {(
                    [
                      ["cron", dict.scheduledTasksView.triggerCron, Repeat],
                      ["interval", dict.scheduledTasksView.triggerInterval, Timer],
                      ["once", dict.scheduledTasksView.triggerOnce, Clock],
                    ] as const
                  ).map(([kind, label, Icon]) => (
                    <button
                      key={kind}
                      type="button"
                      role="radio"
                      aria-checked={draftTriggerKind === kind}
                      className={`nx-sched-mode-btn ${draftTriggerKind === kind ? "is-active" : ""}`}
                      onClick={() => setDraftTriggerKind(kind)}
                    >
                      <Icon size={13} strokeWidth={1.9} aria-hidden="true" />
                      <span>{label}</span>
                    </button>
                  ))}
                </div>
              </div>

              {draftTriggerKind === "cron" && (
                <div className="nx-sched-field is-span-2">
                  <label className="nx-sched-field-label" htmlFor="nx-sched-field-cron">
                    {dict.scheduledTasksView.fieldCronExpr}
                  </label>
                  <input
                    id="nx-sched-field-cron"
                    type="text"
                    className="nx-text-input nx-mono-input"
                    value={draftCronExpr}
                    placeholder={dict.scheduledTasksView.fieldCronPlaceholder}
                    onChange={(e) => setDraftCronExpr(e.target.value)}
                  />
                  <div className="nx-sched-preset-chips">
                    <span className="nx-sched-preset-heading">
                      {dict.scheduledTasksView.fieldCronPresets}:
                    </span>
                    {cronPresets.map((preset) => (
                      <button
                        key={preset.expr}
                        type="button"
                        className={`nx-sched-preset-chip ${
                          draftCronExpr.trim() === preset.expr ? "is-active" : ""
                        }`}
                        onClick={() => setDraftCronExpr(preset.expr)}
                      >
                        <span>{preset.label}</span>
                        <code>{preset.expr}</code>
                      </button>
                    ))}
                  </div>
                </div>
              )}

              {draftTriggerKind === "interval" && (
                <div className="nx-sched-field is-span-2">
                  <label className="nx-sched-field-label" htmlFor="nx-sched-field-interval">
                    {dict.scheduledTasksView.fieldIntervalSec}
                  </label>
                  <div className="nx-sched-interval-row">
                    <input
                      id="nx-sched-field-interval"
                      type="number"
                      min={10}
                      step={10}
                      className="nx-text-input nx-mono-input"
                      value={draftIntervalSec}
                      onChange={(e) => setDraftIntervalSec(e.target.value)}
                    />
                    <div className="nx-sched-preset-chips">
                      {[60, 300, 1800, 3600].map((sec) => (
                        <button
                          key={sec}
                          type="button"
                          className={`nx-sched-preset-chip ${
                            Number(draftIntervalSec) === sec ? "is-active" : ""
                          }`}
                          onClick={() => setDraftIntervalSec(String(sec))}
                        >
                          {formatIntervalHuman(sec * 1000)}
                        </button>
                      ))}
                    </div>
                  </div>
                  <span className="nx-sched-field-hint">
                    {dict.scheduledTasksView.fieldIntervalHint}
                  </span>
                </div>
              )}

              {draftTriggerKind === "once" && (
                <div className="nx-sched-field is-span-2">
                  <label className="nx-sched-field-label" htmlFor="nx-sched-field-once">
                    {dict.scheduledTasksView.fieldOnceAt}
                  </label>
                  <input
                    id="nx-sched-field-once"
                    type="datetime-local"
                    className="nx-text-input nx-mono-input"
                    value={draftOnceAt}
                    onChange={(e) => setDraftOnceAt(e.target.value)}
                  />
                </div>
              )}

              <div className="nx-sched-field is-span-2">
                <label className="nx-sched-field-label" htmlFor="nx-sched-field-prompt">
                  {dict.scheduledTasksView.fieldPrompt}
                </label>
                <textarea
                  id="nx-sched-field-prompt"
                  rows={3}
                  className="nx-sched-textarea"
                  value={draftPrompt}
                  placeholder={dict.scheduledTasksView.fieldPromptPlaceholder}
                  onChange={(e) => setDraftPrompt(e.target.value)}
                />
              </div>
            </div>

            <div className="nx-sched-form-footer">
              <button
                type="button"
                className="nx-secondary-btn"
                onClick={() => setFormOpen(false)}
                disabled={savingForm}
              >
                {dict.scheduledTasksView.cancelBtn}
              </button>
              <button
                type="submit"
                className="nx-primary-btn"
                disabled={savingForm}
                {...axProps("nx-sched-btn-save-task", dict.scheduledTasksView.saveBtn)}
              >
                {savingForm && <Loader2 size={13} className="nx-spin" aria-hidden="true" />}
                <span>
                  {savingForm ? dict.scheduledTasksView.savingBtn : dict.scheduledTasksView.saveBtn}
                </span>
              </button>
            </div>
          </form>
        )}

        {/* Task Cards Grid */}
        {filteredTasks.length === 0 ? (
          <div className="nx-sched-empty">
            <div className="nx-sched-empty-icon" aria-hidden="true">
              <CalendarClock size={24} strokeWidth={1.6} />
            </div>
            <h4>
              {hasActiveFilters
                ? dict.scheduledTasksView.emptyFilteredTitle
                : dict.scheduledTasksView.emptyTitle}
            </h4>
            <p>
              {hasActiveFilters
                ? dict.scheduledTasksView.emptyFilteredSubtitle
                : dict.scheduledTasksView.emptySubtitle}
            </p>
            {hasActiveFilters ? (
              <button
                type="button"
                className="nx-secondary-btn"
                onClick={() => {
                  setSelectedProjectId("all");
                  setSelectedSessionId("all");
                  setStatusFilter("all");
                  setSearchQuery("");
                }}
              >
                {dict.scheduledTasksView.resetFiltersBtn}
              </button>
            ) : (
              <button type="button" className="nx-primary-btn" onClick={openCreateForm}>
                <Plus size={13} strokeWidth={2} aria-hidden="true" />
                <span>{dict.scheduledTasksView.newTaskBtn}</span>
              </button>
            )}
          </div>
        ) : (
          <div className="nx-sched-grid">
            {filteredTasks.map((task) => {
              const project = task.project_id ? projectMap.get(task.project_id) : null;
              const boundSession = task.session_id ? sessionMap.get(task.session_id) : null;
              const targetSessionId = task.last_session_id || task.session_id || null;
              const runStatus: ScheduledTaskRunStatus = task.last_run_status ?? "idle";
              const hasError = runStatus === "failed" || Boolean(task.last_error);
              const isTriggering = Boolean(runningTaskIds[task.task_id]) || runStatus === "running";
              const isConfirmingDelete = confirmDeleteId === task.task_id;

              const triggerKindLabel =
                task.trigger.kind === "cron"
                  ? dict.scheduledTasksView.triggerCron
                  : task.trigger.kind === "interval"
                    ? dict.scheduledTasksView.triggerInterval
                    : dict.scheduledTasksView.triggerOnce;

              const triggerValueLabel =
                task.trigger.kind === "cron"
                  ? task.trigger.expr
                  : task.trigger.kind === "interval"
                    ? formatIntervalHuman(task.trigger.every_ms)
                    : formatDateTime(task.trigger.run_at_ms);

              const runStatusLabel =
                runStatus === "running"
                  ? dict.scheduledTasksView.runStateRunning
                  : runStatus === "succeeded"
                    ? dict.scheduledTasksView.runStateSucceeded
                    : runStatus === "failed"
                      ? dict.scheduledTasksView.runStateFailed
                      : dict.scheduledTasksView.runStateIdle;

              return (
                <article
                  key={task.task_id}
                  className={`nx-sched-card ${task.enabled ? "is-enabled" : "is-paused"} ${
                    hasError ? "has-error" : ""
                  }`}
                >
                  <div className="nx-sched-card-head">
                    <div className="nx-sched-card-title-wrap">
                      <h3 className="nx-sched-card-title" title={task.title}>
                        {task.title}
                      </h3>
                      <div className="nx-sched-card-badges">
                        <span className={`nx-sched-trigger-badge is-${task.trigger.kind}`}>
                          <span>{triggerKindLabel}</span>
                          <code>{triggerValueLabel}</code>
                        </span>
                        <span className={`nx-sched-run-pill is-${runStatus}`}>
                          {runStatus === "running" && (
                            <Loader2 size={10} className="nx-spin" aria-hidden="true" />
                          )}
                          <span>{runStatusLabel}</span>
                        </span>
                      </div>
                    </div>

                    <button
                      type="button"
                      role="switch"
                      aria-checked={task.enabled}
                      aria-label={
                        task.enabled
                          ? dict.scheduledTasksView.togglePauseAria
                          : dict.scheduledTasksView.toggleEnableAria
                      }
                      className={`nx-switch ${task.enabled ? "is-on" : ""}`}
                      onClick={() => void onToggleTask(task.task_id, !task.enabled)}
                    >
                      <span className="nx-switch-thumb" />
                    </button>
                  </div>

                  {/* Project & Session Binding Row */}
                  <div className="nx-sched-card-meta">
                    <span className="nx-sched-meta-tag">
                      <FolderGit2 size={11} strokeWidth={1.8} aria-hidden="true" />
                      <span>{project?.name ?? dict.scheduledTasksView.unknownProject}</span>
                    </span>
                    <span className="nx-sched-meta-tag">
                      <MessageSquare size={11} strokeWidth={1.8} aria-hidden="true" />
                      <span>{boundSession?.title ?? dict.scheduledTasksView.unboundSession}</span>
                    </span>
                  </div>

                  {/* Prompt Preview */}
                  <p className="nx-sched-card-prompt">{task.prompt}</p>

                  {/* Timing Info */}
                  <div className="nx-sched-timing-grid">
                    <div className="nx-sched-timing-cell">
                      <span className="nx-sched-timing-label">
                        {dict.scheduledTasksView.nextRunLabel}
                      </span>
                      <span className="nx-sched-timing-val">
                        {task.enabled && task.next_run_at_ms
                          ? formatDateTime(task.next_run_at_ms)
                          : dict.scheduledTasksView.noNextRun}
                      </span>
                    </div>
                    <div className="nx-sched-timing-cell">
                      <span className="nx-sched-timing-label">
                        {dict.scheduledTasksView.lastRunLabel}
                      </span>
                      <span className="nx-sched-timing-val">
                        {task.last_run_at_ms
                          ? formatDateTime(task.last_run_at_ms)
                          : dict.scheduledTasksView.neverRun}
                      </span>
                    </div>
                  </div>

                  {/* Prominent Error Summary when Failed */}
                  {hasError && task.last_error && (
                    <div className="nx-sched-error-banner" role="alert">
                      <AlertCircle size={13} strokeWidth={2} aria-hidden="true" />
                      <div className="nx-sched-error-text">
                        <strong>{dict.scheduledTasksView.lastErrorPrefix}: </strong>
                        <span>{task.last_error}</span>
                      </div>
                    </div>
                  )}

                  {/* Card Footer Actions */}
                  <div className="nx-sched-card-footer">
                    <button
                      type="button"
                      className="nx-mini-btn is-primary"
                      disabled={isTriggering}
                      onClick={() => void handleRunNow(task.task_id)}
                    >
                      {isTriggering ? (
                        <Loader2 size={11} className="nx-spin" aria-hidden="true" />
                      ) : (
                        <Play size={11} strokeWidth={2} aria-hidden="true" />
                      )}
                      <span>
                        {isTriggering
                          ? dict.scheduledTasksView.runningNowBtn
                          : dict.scheduledTasksView.runNowBtn}
                      </span>
                    </button>

                    {onOpenSession && targetSessionId && (
                      <button
                        type="button"
                        className="nx-mini-btn"
                        onClick={() => onOpenSession(targetSessionId)}
                      >
                        <ExternalLink size={11} strokeWidth={1.8} aria-hidden="true" />
                        <span>{dict.scheduledTasksView.viewSessionBtn}</span>
                      </button>
                    )}

                    <div className="nx-sched-card-footer-right">
                      <button
                        type="button"
                        className="nx-mini-btn"
                        onClick={() => openEditForm(task)}
                      >
                        <Pencil size={11} strokeWidth={1.8} aria-hidden="true" />
                        <span>{dict.scheduledTasksView.editBtn}</span>
                      </button>

                      {isConfirmingDelete ? (
                        <button
                          type="button"
                          className="nx-mini-btn is-danger"
                          onClick={() => {
                            setConfirmDeleteId(null);
                            void onDeleteTask(task.task_id);
                          }}
                        >
                          <Trash2 size={11} strokeWidth={1.9} aria-hidden="true" />
                          <span>{dict.scheduledTasksView.confirmDeleteBtn}</span>
                        </button>
                      ) : (
                        <button
                          type="button"
                          className="nx-mini-btn is-danger"
                          onClick={() => setConfirmDeleteId(task.task_id)}
                        >
                          <Trash2 size={11} strokeWidth={1.8} aria-hidden="true" />
                          <span>{dict.scheduledTasksView.deleteBtn}</span>
                        </button>
                      )}
                    </div>
                  </div>
                </article>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );

  if (variant === "page") {
    return surface;
  }

  return (
    <div
      className="nx-modal-scrim"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      {surface}
    </div>
  );
};
