import React, { useState } from "react";
import { Database, FolderPlus, Search, X } from "lucide-react";
import { axProps } from "../lib/axContract";
import type { Dictionary } from "../lib/i18n";
import type { RagHitSummary, RagIndexStats } from "../lib/wireProtocol";

export interface RagViewProps {
  open: boolean;
  dict: Dictionary;
  stats: RagIndexStats | null;
  onClose: () => void;
  onIndexPaths: (paths: string[]) => Promise<void>;
  onQueryRag: (query: string) => Promise<RagHitSummary[]>;
}

export const RagView: React.FC<RagViewProps> = ({
  open,
  dict,
  stats,
  onClose,
  onIndexPaths,
  onQueryRag,
}) => {
  const [pathsInput, setPathsInput] = useState("docs, crates/nexus-protocol");
  const [indexing, setIndexing] = useState(false);
  const [queryInput, setQueryInput] = useState("");
  const [searching, setSearching] = useState(false);
  const [hits, setHits] = useState<RagHitSummary[]>([]);

  if (!open) return null;

  const handleIndex = async (e: React.FormEvent) => {
    e.preventDefault();
    const paths = pathsInput
      .split(",")
      .map((p) => p.trim())
      .filter(Boolean);
    if (paths.length === 0 || indexing) return;
    setIndexing(true);
    try {
      await onIndexPaths(paths);
    } finally {
      setIndexing(false);
    }
  };

  const handleSearch = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!queryInput.trim() || searching) return;
    setSearching(true);
    try {
      const results = await onQueryRag(queryInput.trim());
      setHits(results);
    } finally {
      setSearching(false);
    }
  };

  return (
    <div
      className="nx-modal-scrim"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <dialog
        open
        role="dialog"
        aria-modal="true"
        className="nx-sheet-modal"
        {...axProps("nx-rag-dialog-main", dict.rag.dialogAria)}
      >
        <header className="nx-sheet-header">
          <div className="nx-sheet-title-wrap">
            <Database size={16} strokeWidth={1.75} aria-hidden="true" />
            <div>
              <h2 className="nx-sheet-title">{dict.rag.title}</h2>
              <p className="nx-sheet-subtitle">{dict.rag.subtitle}</p>
            </div>
          </div>
          <button
            type="button"
            className="nx-icon-btn"
            onClick={onClose}
            {...axProps("nx-rag-btn-close", dict.rag.closeAria)}
          >
            <X size={16} strokeWidth={1.75} aria-hidden="true" />
          </button>
        </header>

        <div className="nx-sheet-scroll">
          {/* Live Stats Strip */}
          <div className="nx-rag-stats-grid">
            <div className="nx-rag-stat-cell">
              <span className="nx-rag-stat-label">{dict.rag.statsDocs}</span>
              <span className="nx-rag-stat-val">{stats?.total_documents ?? 0}</span>
            </div>
            <div className="nx-rag-stat-cell">
              <span className="nx-rag-stat-label">{dict.rag.statsChunks}</span>
              <span className="nx-rag-stat-val">{stats?.total_chunks ?? 0}</span>
            </div>
            <div className="nx-rag-stat-cell">
              <span className="nx-rag-stat-label">{dict.rag.statsProvider}</span>
              <span className="nx-rag-stat-val nx-rwi-mono">
                {stats?.embedding_provider ?? "—"}
              </span>
            </div>
            <div className="nx-rag-stat-cell">
              <span className="nx-rag-stat-label">{dict.rag.statsDims}</span>
              <span className="nx-rag-stat-val nx-rwi-mono">
                {stats?.embedding_dimensions ?? 0}d
              </span>
            </div>
          </div>

          {/* Index Local Paths */}
          <section className="nx-settings-group">
            <h3 className="nx-settings-h3">{dict.rag.indexHeading}</h3>
            <form className="nx-schema-form" onSubmit={(e) => void handleIndex(e)}>
              <input
                type="text"
                value={pathsInput}
                placeholder={dict.rag.indexPlaceholder}
                className="nx-text-input"
                onChange={(e) => setPathsInput(e.target.value)}
                {...axProps("nx-rag-input-paths", dict.rag.indexHeading)}
              />
              <button
                type="submit"
                disabled={indexing}
                className="nx-primary-btn"
                {...axProps("nx-rag-btn-index", dict.rag.indexBtn)}
              >
                <FolderPlus size={13} strokeWidth={1.8} aria-hidden="true" />
                <span>{indexing ? dict.rag.indexingBtn : dict.rag.indexBtn}</span>
              </button>
            </form>
          </section>

          {/* Hybrid BM25 + Vector + Rerank Live Query */}
          <section className="nx-settings-group">
            <h3 className="nx-settings-h3">{dict.rag.queryHeading}</h3>
            <form className="nx-schema-form" onSubmit={(e) => void handleSearch(e)}>
              <input
                type="search"
                value={queryInput}
                placeholder={dict.rag.queryPlaceholder}
                className="nx-text-input"
                onChange={(e) => setQueryInput(e.target.value)}
                {...axProps("nx-rag-input-query", dict.rag.queryHeading)}
              />
              <button
                type="submit"
                disabled={searching}
                className="nx-secondary-btn"
                {...axProps("nx-rag-btn-search", dict.rag.queryBtn)}
              >
                <Search size={13} strokeWidth={1.8} aria-hidden="true" />
                <span>{dict.rag.queryBtn}</span>
              </button>
            </form>

            {hits.length === 0 ? (
              <p className="nx-rwi-muted">{dict.rag.queryEmpty}</p>
            ) : (
              <div className="nx-rag-hits-list">
                {hits.map((hit) => (
                  <article key={hit.chunk_id} className="nx-rag-hit-card">
                    <div className="nx-rag-hit-head">
                      <code className="nx-mono-path">{hit.source_path}</code>
                      {hit.heading && <span className="nx-rag-hit-heading">{hit.heading}</span>}
                    </div>
                    <p className="nx-rag-hit-snippet">{hit.snippet}</p>
                    <div className="nx-rag-score-row">
                      <span className="nx-rwi-pill is-ok">
                        {dict.rag.scoreBadge} {hit.score.toFixed(3)}
                      </span>
                      {hit.bm25_rank !== null && (
                        <span className="nx-rwi-pill is-muted">
                          {dict.rag.bm25Badge} #{hit.bm25_rank}
                        </span>
                      )}
                      {hit.vector_rank !== null && (
                        <span className="nx-rwi-pill is-muted">
                          {dict.rag.vectorBadge} #{hit.vector_rank}
                        </span>
                      )}
                      {hit.rerank_score !== null && (
                        <span className="nx-rwi-pill is-muted">
                          {dict.rag.rerankBadge} {hit.rerank_score.toFixed(3)}
                        </span>
                      )}
                    </div>
                  </article>
                ))}
              </div>
            )}
          </section>
        </div>
      </dialog>
    </div>
  );
};
