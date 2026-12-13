import React, { useEffect, useRef, useState } from "react";
import {
  AlertCircle,
  Download,
  FolderGit2,
  FolderOpen,
  FolderPlus,
  GitBranch,
  Info,
  Loader2,
  Terminal,
  X,
} from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import { isTauriRuntime, nexusBridge } from "../lib/tauriBridge";
import { useAppearance } from "../lib/useAppearance";
import { WallpaperLayer } from "./WallpaperLayer";

export type ProjectWizardSourceKind = "git_clone" | "local_folder" | "blank_project";

export interface ProjectWizardSubmitPayload {
  source: ProjectWizardSourceKind;
  name: string;
  root_path: string;
  git_url?: string;
  default_branch: string;
  enable_worktree_by_default: boolean;
  init_script?: string;
}

export interface ProjectWizardModalProps {
  open: boolean;
  dict: Dictionary;
  defaultBaseDir?: string;
  onClose: () => void;
  onSubmitInit: (payload: ProjectWizardSubmitPayload) => Promise<void> | void;
}

function deriveRepoNameFromUrl(rawUrl: string): string {
  const cleaned = rawUrl.trim().replace(/\/+$/, "");
  if (!cleaned) return "";
  const segment = cleaned.split(/[/:]/).pop() ?? "";
  return segment.replace(/\.git$/i, "").trim();
}

function deriveFolderBasename(rawPath: string): string {
  const cleaned = rawPath.trim().replace(/[\\/]+$/, "");
  if (!cleaned) return "";
  const parts = cleaned.split(/[\\/]/);
  return parts[parts.length - 1] ?? "";
}

function joinDir(baseDir: string, childName: string): string {
  const cleanBase = baseDir.trim().replace(/\/+$/, "");
  const cleanChild = childName.trim().replace(/^\/+/, "");
  if (!cleanBase) return cleanChild;
  if (!cleanChild) return cleanBase;
  return `${cleanBase}/${cleanChild}`;
}

export const ProjectWizardModal: React.FC<ProjectWizardModalProps> = ({
  open,
  dict,
  defaultBaseDir = "~/workspace",
  onClose,
  onSubmitInit,
}) => {
  const appearance = useAppearance();
  const [source, setSource] = useState<ProjectWizardSourceKind>("git_clone");

  // Git Clone fields
  const [gitUrl, setGitUrl] = useState("");
  const [gitPath, setGitPath] = useState("");
  const [gitPathTouched, setGitPathTouched] = useState(false);

  // Local Folder fields
  const [localPath, setLocalPath] = useState("");
  const [localName, setLocalName] = useState("");

  // Blank Project fields
  const [blankName, setBlankName] = useState("");
  const [blankPath, setBlankPath] = useState("");
  const [blankPathTouched, setBlankPathTouched] = useState(false);

  // Common initialization settings
  const [defaultBranch, setDefaultBranch] = useState("main");
  const [enableWorktreeByDefault, setEnableWorktreeByDefault] = useState(true);
  const [initScript, setInitScript] = useState("");

  const [submitting, setSubmitting] = useState(false);
  const [pickerHint, setPickerHint] = useState<string | null>(null);
  const folderPickerRef = useRef<HTMLInputElement | null>(null);
  const folderPickerTargetRef = useRef<"git" | "local" | "blank">("local");

  const isEn = dict.projectWizard.cancelBtn === "Cancel";

  const applyPickedFolder = (
    target: "git" | "local" | "blank",
    pickedPathOrName: string,
    isAbsolute: boolean
  ) => {
    const resolvedPath = isAbsolute
      ? pickedPathOrName
      : joinDir(defaultBaseDir, pickedPathOrName);
    const folderName = deriveFolderBasename(resolvedPath) || pickedPathOrName;
    if (target === "git") {
      setGitPathTouched(true);
      setGitPath(resolvedPath);
    } else if (target === "local") {
      setLocalPath(resolvedPath);
      if (!localName.trim() && folderName) setLocalName(folderName);
    } else {
      setBlankPathTouched(true);
      setBlankPath(resolvedPath);
      if (!blankName.trim() && folderName) setBlankName(folderName);
    }
    setPickerHint(
      isAbsolute
        ? null
        : isEn
          ? `Selected "${folderName}". Confirm the full folder path above if stored outside ${defaultBaseDir}.`
          : `已选择「${folderName}」，若不在 ${defaultBaseDir} 下请在上方确认完整路径。`
    );
  };

  const handleBrowseFolder = async (target: "git" | "local" | "blank") => {
    folderPickerTargetRef.current = target;
    setPickerHint(null);
    try {
      const nativePicked = await nexusBridge.pickWorkspaceDirectory(
        isEn ? "Select workspace folder" : "选择工作区目录"
      );
      if (nativePicked) {
        applyPickedFolder(target, nativePicked, true);
        return;
      }
      if (isTauriRuntime()) {
        return;
      }
    } catch (err) {
      if (isTauriRuntime()) {
        setPickerHint(
          err instanceof Error && err.message
            ? err.message
            : isEn
              ? "Could not open native folder picker."
              : "无法打开系统目录选择器。"
        );
        return;
      }
    }
    const win = window as unknown as {
      showDirectoryPicker?: () => Promise<{ name?: string; path?: string }>;
    };
    if (typeof win.showDirectoryPicker === "function") {
      try {
        const handle = await win.showDirectoryPicker();
        if (handle?.path && handle.path.startsWith("/")) {
          applyPickedFolder(target, handle.path, true);
          return;
        }
        if (handle?.name) {
          applyPickedFolder(target, handle.name, false);
          return;
        }
      } catch (err) {
        if ((err as { name?: string })?.name === "AbortError") return;
      }
    }
    folderPickerRef.current?.click();
  };
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setErrorMsg(null);
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !submitting) {
        e.preventDefault();
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [open, submitting, onClose]);

  if (!open) return null;

  const handleGitUrlChange = (val: string) => {
    setGitUrl(val);
    if (!gitPathTouched) {
      const repoName = deriveRepoNameFromUrl(val);
      setGitPath(repoName ? joinDir(defaultBaseDir, repoName) : "");
    }
  };

  const handleBlankNameChange = (val: string) => {
    setBlankName(val);
    if (!blankPathTouched) {
      const slug = val
        .trim()
        .toLowerCase()
        .replace(/[^a-z0-9._-]+/g, "-")
        .replace(/^-+|-+$/g, "");
      setBlankPath(slug ? joinDir(defaultBaseDir, slug) : "");
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (submitting) return;
    setErrorMsg(null);

    const branch = defaultBranch.trim() || "main";
    const script = initScript.trim() || undefined;
    let payload: ProjectWizardSubmitPayload;

    if (source === "git_clone") {
      const trimmedUrl = gitUrl.trim();
      const trimmedPath = gitPath.trim();
      if (!trimmedUrl) {
        setErrorMsg(dict.projectWizard.errGitUrlRequired);
        return;
      }
      if (!trimmedPath) {
        setErrorMsg(dict.projectWizard.errPathRequired);
        return;
      }
      const derivedName = deriveRepoNameFromUrl(trimmedUrl) || deriveFolderBasename(trimmedPath) || "project";
      payload = {
        source: "git_clone",
        name: derivedName,
        root_path: trimmedPath,
        git_url: trimmedUrl,
        default_branch: branch,
        enable_worktree_by_default: enableWorktreeByDefault,
        init_script: script,
      };
    } else if (source === "local_folder") {
      const trimmedPath = localPath.trim();
      if (!trimmedPath) {
        setErrorMsg(dict.projectWizard.errPathRequired);
        return;
      }
      const resolvedName = localName.trim() || deriveFolderBasename(trimmedPath) || "project";
      payload = {
        source: "local_folder",
        name: resolvedName,
        root_path: trimmedPath,
        default_branch: branch,
        enable_worktree_by_default: enableWorktreeByDefault,
        init_script: script,
      };
    } else {
      const trimmedName = blankName.trim();
      const trimmedPath = blankPath.trim();
      if (!trimmedName) {
        setErrorMsg(dict.projectWizard.errNameRequired);
        return;
      }
      if (!trimmedPath) {
        setErrorMsg(dict.projectWizard.errPathRequired);
        return;
      }
      payload = {
        source: "blank_project",
        name: trimmedName,
        root_path: trimmedPath,
        default_branch: branch,
        enable_worktree_by_default: enableWorktreeByDefault,
        init_script: script,
      };
    }

    setSubmitting(true);
    try {
      await onSubmitInit(payload);
      onClose();
    } catch (err) {
      setErrorMsg(err instanceof Error && err.message ? err.message : dict.projectWizard.errGeneric);
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div
      className="nx-modal-scrim nx-project-wizard-scrim"
      onClick={(e) => {
        if (e.target === e.currentTarget && !submitting) onClose();
      }}
    >
      <WallpaperLayer
        scene="project_init"
        config={appearance.wallpapers.project_init}
        resolvedTheme={appearance.resolvedTheme}
        material={appearance.uiMaterial}
        reduceMotion={appearance.reduceMotion}
        gpuBudget={appearance.gpuBudget}
      />
      <dialog
        open
        role="dialog"
        aria-modal="true"
        className="nx-project-wizard"
        {...axProps("nx-project-wizard-modal", dict.projectWizard.dialogAria)}
      >
        <header className="nx-wizard-header">
          <div className="nx-wizard-title-wrap">
            <span className="nx-wizard-header-icon" aria-hidden="true">
              <FolderGit2 size={17} strokeWidth={1.85} />
            </span>
            <div>
              <h2 className="nx-wizard-title">{dict.projectWizard.title}</h2>
              <p className="nx-wizard-subtitle">{dict.projectWizard.subtitle}</p>
            </div>
          </div>
          <button
            type="button"
            className="nx-icon-btn"
            disabled={submitting}
            onClick={onClose}
            {...axProps("nx-wizard-btn-close", dict.projectWizard.closeAria)}
          >
            <X size={16} strokeWidth={1.8} aria-hidden="true" />
          </button>
        </header>

        <form className="nx-wizard-form" onSubmit={(e) => void handleSubmit(e)}>
          <div className="nx-wizard-body">
            {/* 3-Choose-1 Source Switcher Cards */}
            <section className="nx-wizard-section">
              <h3 className="nx-wizard-section-title">{dict.projectWizard.sourceSectionTitle}</h3>
              <div
                className="nx-wizard-source-grid"
                role="radiogroup"
                aria-label={dict.projectWizard.sourceSectionTitle}
              >
                <button
                  type="button"
                  role="radio"
                  aria-checked={source === "git_clone"}
                  className={`nx-wizard-source-card ${source === "git_clone" ? "is-selected" : ""}`}
                  onClick={() => {
                    setSource("git_clone");
                    setErrorMsg(null);
                  }}
                  {...axProps("nx-wizard-source-git", dict.projectWizard.sourceGitTitle)}
                >
                  <div className="nx-wizard-source-top">
                    <span className="nx-wizard-source-icon" aria-hidden="true">
                      <Download size={15} strokeWidth={1.9} />
                    </span>
                    <span className="nx-wizard-source-badge">
                      {dict.projectWizard.sourceGitBadge}
                    </span>
                  </div>
                  <div className="nx-wizard-source-title">{dict.projectWizard.sourceGitTitle}</div>
                  <p className="nx-wizard-source-desc">{dict.projectWizard.sourceGitDesc}</p>
                </button>

                <button
                  type="button"
                  role="radio"
                  aria-checked={source === "local_folder"}
                  className={`nx-wizard-source-card ${
                    source === "local_folder" ? "is-selected" : ""
                  }`}
                  onClick={() => {
                    setSource("local_folder");
                    setErrorMsg(null);
                  }}
                  {...axProps("nx-wizard-source-local", dict.projectWizard.sourceLocalTitle)}
                >
                  <div className="nx-wizard-source-top">
                    <span className="nx-wizard-source-icon" aria-hidden="true">
                      <FolderOpen size={15} strokeWidth={1.9} />
                    </span>
                    <span className="nx-wizard-source-badge">
                      {dict.projectWizard.sourceLocalBadge}
                    </span>
                  </div>
                  <div className="nx-wizard-source-title">
                    {dict.projectWizard.sourceLocalTitle}
                  </div>
                  <p className="nx-wizard-source-desc">{dict.projectWizard.sourceLocalDesc}</p>
                </button>

                <button
                  type="button"
                  role="radio"
                  aria-checked={source === "blank_project"}
                  className={`nx-wizard-source-card ${
                    source === "blank_project" ? "is-selected" : ""
                  }`}
                  onClick={() => {
                    setSource("blank_project");
                    setErrorMsg(null);
                  }}
                  {...axProps("nx-wizard-source-blank", dict.projectWizard.sourceBlankTitle)}
                >
                  <div className="nx-wizard-source-top">
                    <span className="nx-wizard-source-icon" aria-hidden="true">
                      <FolderPlus size={15} strokeWidth={1.9} />
                    </span>
                    <span className="nx-wizard-source-badge">
                      {dict.projectWizard.sourceBlankBadge}
                    </span>
                  </div>
                  <div className="nx-wizard-source-title">
                    {dict.projectWizard.sourceBlankTitle}
                  </div>
                  <p className="nx-wizard-source-desc">{dict.projectWizard.sourceBlankDesc}</p>
                </button>
              </div>
            </section>

            {/* Source-Specific Inputs */}
            <section className="nx-wizard-fields">
              {source === "git_clone" && (
                <>
                  <div className="nx-wizard-field">
                    <label className="nx-wizard-label" htmlFor="nx-wizard-git-url">
                      {dict.projectWizard.gitUrlLabel}
                    </label>
                    <input
                      id="nx-wizard-git-url"
                      type="text"
                      className="nx-text-input nx-mono-input"
                      value={gitUrl}
                      placeholder={dict.projectWizard.gitUrlPlaceholder}
                      onChange={(e) => handleGitUrlChange(e.target.value)}
                    />
                  </div>
                  <div className="nx-wizard-field">
                    <label className="nx-wizard-label" htmlFor="nx-wizard-git-path">
                      {dict.projectWizard.gitPathLabel}
                    </label>
                    <div className="nx-wizard-path-row">
                      <input
                        id="nx-wizard-git-path"
                        type="text"
                        className="nx-text-input nx-mono-input"
                        value={gitPath}
                        placeholder={dict.projectWizard.gitPathPlaceholder}
                        onChange={(e) => {
                          setGitPathTouched(true);
                          setGitPath(e.target.value);
                        }}
                      />
                      <button
                        type="button"
                        className="nx-secondary-btn nx-wizard-browse-btn"
                        onClick={() => void handleBrowseFolder("git")}
                        {...axProps("nx-wizard-btn-browse-git", isEn ? "Browse folder" : "选择目录")}
                      >
                        <FolderOpen size={13} strokeWidth={1.85} aria-hidden="true" />
                        <span>{isEn ? "Browse…" : "选择目录…"}</span>
                      </button>
                    </div>
                    <span className="nx-wizard-hint">{dict.projectWizard.gitPathHint}</span>
                  </div>
                </>
              )}

              {source === "local_folder" && (
                <>
                  <div className="nx-wizard-field">
                    <label className="nx-wizard-label" htmlFor="nx-wizard-local-path">
                      {dict.projectWizard.localPathLabel}
                    </label>
                    <div className="nx-wizard-path-row">
                      <input
                        id="nx-wizard-local-path"
                        type="text"
                        className="nx-text-input nx-mono-input"
                        value={localPath}
                        placeholder={dict.projectWizard.localPathPlaceholder}
                        onChange={(e) => setLocalPath(e.target.value)}
                      />
                      <button
                        type="button"
                        className="nx-secondary-btn nx-wizard-browse-btn"
                        onClick={() => void handleBrowseFolder("local")}
                        {...axProps("nx-wizard-btn-browse-local", isEn ? "Browse folder" : "选择目录")}
                      >
                        <FolderOpen size={13} strokeWidth={1.85} aria-hidden="true" />
                        <span>{isEn ? "Browse…" : "选择目录…"}</span>
                      </button>
                    </div>
                    <span className="nx-wizard-hint">{dict.projectWizard.localPathHint}</span>
                  </div>
                  <div className="nx-wizard-field">
                    <label className="nx-wizard-label" htmlFor="nx-wizard-local-name">
                      {dict.projectWizard.localNameLabel}
                    </label>
                    <input
                      id="nx-wizard-local-name"
                      type="text"
                      className="nx-text-input"
                      value={localName}
                      placeholder={dict.projectWizard.localNamePlaceholder}
                      onChange={(e) => setLocalName(e.target.value)}
                    />
                  </div>
                  <div className="nx-wizard-info-note">
                    <Info size={14} strokeWidth={1.9} aria-hidden="true" />
                    <span>{dict.projectWizard.localDetectNote}</span>
                  </div>
                </>
              )}

              {source === "blank_project" && (
                <>
                  <div className="nx-wizard-field">
                    <label className="nx-wizard-label" htmlFor="nx-wizard-blank-name">
                      {dict.projectWizard.blankNameLabel}
                    </label>
                    <input
                      id="nx-wizard-blank-name"
                      type="text"
                      className="nx-text-input"
                      value={blankName}
                      placeholder={dict.projectWizard.blankNamePlaceholder}
                      onChange={(e) => handleBlankNameChange(e.target.value)}
                    />
                  </div>
                  <div className="nx-wizard-field">
                    <label className="nx-wizard-label" htmlFor="nx-wizard-blank-path">
                      {dict.projectWizard.blankPathLabel}
                    </label>
                    <div className="nx-wizard-path-row">
                      <input
                        id="nx-wizard-blank-path"
                        type="text"
                        className="nx-text-input nx-mono-input"
                        value={blankPath}
                        placeholder={dict.projectWizard.blankPathPlaceholder}
                        onChange={(e) => {
                          setBlankPathTouched(true);
                          setBlankPath(e.target.value);
                        }}
                      />
                      <button
                        type="button"
                        className="nx-secondary-btn nx-wizard-browse-btn"
                        onClick={() => void handleBrowseFolder("blank")}
                        {...axProps("nx-wizard-btn-browse-blank", isEn ? "Browse folder" : "选择目录")}
                      >
                        <FolderOpen size={13} strokeWidth={1.85} aria-hidden="true" />
                        <span>{isEn ? "Browse…" : "选择目录…"}</span>
                      </button>
                    </div>
                  </div>
                  <div className="nx-wizard-info-note">
                    <Info size={14} strokeWidth={1.9} aria-hidden="true" />
                    <span>{dict.projectWizard.blankInitNote}</span>
                  </div>
                </>
              )}

              <input
                ref={folderPickerRef}
                type="file"
                hidden
                {...({ webkitdirectory: "", directory: "" } as Record<string, string>)}
                onChange={(e) => {
                  const first = e.target.files?.[0] as
                    | (File & { path?: string; webkitRelativePath?: string })
                    | undefined;
                  if (first) {
                    if (typeof first.path === "string" && first.path.includes("/")) {
                      const dir = first.path.replace(/\/[^/]+$/, "");
                      applyPickedFolder(folderPickerTargetRef.current, dir || first.path, true);
                    } else if (first.webkitRelativePath) {
                      const topDir = first.webkitRelativePath.split("/")[0] || first.name;
                      applyPickedFolder(folderPickerTargetRef.current, topDir, false);
                    } else if (first.name) {
                      applyPickedFolder(folderPickerTargetRef.current, first.name, false);
                    }
                  }
                  e.target.value = "";
                }}
              />
              {pickerHint && (
                <div className="nx-wizard-info-note" role="status">
                  <Info size={13} strokeWidth={1.85} aria-hidden="true" />
                  <span>{pickerHint}</span>
                </div>
              )}
            </section>

            {/* Common Initialization Config */}
            <section className="nx-wizard-config-box">
              <h3 className="nx-wizard-section-title">{dict.projectWizard.configSectionTitle}</h3>

              <div className="nx-wizard-config-row">
                <div className="nx-wizard-field">
                  <label className="nx-wizard-label" htmlFor="nx-wizard-default-branch">
                    <GitBranch size={12} strokeWidth={1.9} aria-hidden="true" />
                    <span>{dict.projectWizard.defaultBranchLabel}</span>
                  </label>
                  <input
                    id="nx-wizard-default-branch"
                    type="text"
                    className="nx-text-input nx-mono-input"
                    value={defaultBranch}
                    placeholder={dict.projectWizard.defaultBranchPlaceholder}
                    onChange={(e) => setDefaultBranch(e.target.value)}
                  />
                </div>

                <div className="nx-wizard-field">
                  <label className="nx-wizard-label" htmlFor="nx-wizard-init-script">
                    <Terminal size={12} strokeWidth={1.9} aria-hidden="true" />
                    <span>{dict.projectWizard.initScriptLabel}</span>
                  </label>
                  <input
                    id="nx-wizard-init-script"
                    type="text"
                    className="nx-text-input nx-mono-input"
                    value={initScript}
                    placeholder={dict.projectWizard.initScriptPlaceholder}
                    onChange={(e) => setInitScript(e.target.value)}
                  />
                  <span className="nx-wizard-hint">{dict.projectWizard.initScriptHint}</span>
                </div>
              </div>

              <div className="nx-wizard-toggle-row">
                <div className="nx-wizard-toggle-copy">
                  <span className="nx-wizard-toggle-title">
                    {dict.projectWizard.worktreeToggleTitle}
                  </span>
                  <span className="nx-wizard-toggle-desc">
                    {dict.projectWizard.worktreeToggleDesc}
                  </span>
                </div>
                <button
                  type="button"
                  role="switch"
                  aria-checked={enableWorktreeByDefault}
                  className={`nx-switch ${enableWorktreeByDefault ? "is-on" : ""}`}
                  onClick={() => setEnableWorktreeByDefault((prev) => !prev)}
                  {...axProps(
                    "nx-wizard-switch-worktree",
                    dict.projectWizard.worktreeToggleTitle
                  )}
                >
                  <span className="nx-switch-thumb" />
                </button>
              </div>
            </section>

            {errorMsg && (
              <div className="nx-wizard-error-banner" role="alert">
                <AlertCircle size={14} strokeWidth={2} aria-hidden="true" />
                <span>{errorMsg}</span>
              </div>
            )}
          </div>

          <footer className="nx-wizard-footer">
            <button
              type="button"
              className="nx-secondary-btn"
              disabled={submitting}
              onClick={onClose}
            >
              {dict.projectWizard.cancelBtn}
            </button>
            <button
              type="submit"
              className="nx-primary-btn"
              disabled={submitting}
              {...axProps("nx-wizard-btn-submit", dict.projectWizard.submitBtn)}
            >
              {submitting && <Loader2 size={13} className="nx-spin" aria-hidden="true" />}
              <span>
                {submitting ? dict.projectWizard.submittingBtn : dict.projectWizard.submitBtn}
              </span>
            </button>
          </footer>
        </form>
      </dialog>
    </div>
  );
};
