import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type FormEvent,
  type ReactNode,
} from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { api, errorText, pickFolders } from "./api";
import type {
  IndexProgress,
  IndexSummary,
  ImageRecognitionMode,
  SearchResult,
  Snapshot,
  TextEmbeddingMode,
  WatchStatus,
} from "./types";

const EXAMPLE_QUERIES = ["今年的文件", "上个月客户的报价单", "采购合同", "报销", "会议纪要"];
const REPO_URL = "https://github.com/zhumeng-111/xunji";
const ISSUES_URL = "https://github.com/zhumeng-111/xunji/issues";
const AUTHOR_URL = "https://github.com/zhumeng-111";
const LICENSE_URL = "https://github.com/zhumeng-111/xunji/blob/main/LICENSE";

type IconName =
  | "search"
  | "folder"
  | "plus"
  | "trash"
  | "open"
  | "locate"
  | "lock"
  | "refresh"
  | "spark"
  | "settings"
  | "cloud"
  | "info"
  | "text";

function Icon({ name, size = 18 }: { name: IconName; size?: number }) {
  const common = {
    width: size,
    height: size,
    viewBox: "0 0 24 24",
    fill: "none",
    stroke: "currentColor",
    strokeWidth: 1.8,
    strokeLinecap: "round" as const,
    strokeLinejoin: "round" as const,
  };

  switch (name) {
    case "search":
      return (
        <svg {...common} aria-hidden="true">
          <circle cx="11" cy="11" r="7" />
          <path d="m20 20-3.6-3.6" />
        </svg>
      );
    case "folder":
      return (
        <svg {...common} aria-hidden="true">
          <path d="M3.5 7.5A1.5 1.5 0 0 1 5 6h4l2 2h8a1.5 1.5 0 0 1 1.5 1.5v7A1.5 1.5 0 0 1 19 18H5a1.5 1.5 0 0 1-1.5-1.5z" />
        </svg>
      );
    case "plus":
      return (
        <svg {...common} aria-hidden="true">
          <path d="M12 5v14M5 12h14" />
        </svg>
      );
    case "trash":
      return (
        <svg {...common} aria-hidden="true">
          <path d="M4 7h16M9 7V5h6v2" />
          <path d="m7 7 1 12h8l1-12M10 11v5M14 11v5" />
        </svg>
      );
    case "open":
      return (
        <svg {...common} aria-hidden="true">
          <path d="M14 4h6v6M20 4l-9 9" />
          <path d="M10 6H6a2 2 0 0 0-2 2v10a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2v-4" />
        </svg>
      );
    case "locate":
      return (
        <svg {...common} aria-hidden="true">
          <path d="M4 6.5A1.5 1.5 0 0 1 5.5 5h4l2 2h7A1.5 1.5 0 0 1 20 8.5v8a1.5 1.5 0 0 1-1.5 1.5h-13A1.5 1.5 0 0 1 4 16.5z" />
          <circle cx="12" cy="12.5" r="2.2" />
        </svg>
      );
    case "lock":
      return (
        <svg {...common} aria-hidden="true">
          <rect x="5" y="10" width="14" height="10" rx="2" />
          <path d="M8 10V8a4 4 0 0 1 8 0v2" />
        </svg>
      );
    case "refresh":
      return (
        <svg {...common} aria-hidden="true">
          <path d="M20 12a8 8 0 0 1-13.7 5.6M4 12a8 8 0 0 1 13.7-5.6" />
          <path d="M20 4v5h-5M4 20v-5h5" />
        </svg>
      );
    case "spark":
      return (
        <svg {...common} aria-hidden="true">
          <path d="m12 3 1.8 4.7L18.5 9.5l-4.7 1.8L12 16l-1.8-4.7L5.5 9.5l4.7-1.8z" />
          <path d="m19 15 .8 2.2L22 18l-2.2.8L19 21l-.8-2.2L16 18l2.2-.8z" />
        </svg>
      );
    case "settings":
      return (
        <svg {...common} aria-hidden="true">
          <circle cx="12" cy="12" r="3.2" />
          <path d="M12 2.5v3M12 18.5v3M2.5 12h3M18.5 12h3M5.3 5.3l2.1 2.1M16.6 16.6l2.1 2.1M18.7 5.3l-2.1 2.1M7.4 16.6l-2.1 2.1" />
        </svg>
      );
    case "cloud":
      return (
        <svg {...common} aria-hidden="true">
          <path d="M7 18h10a4 4 0 0 0 .6-7.95A6 6 0 0 0 6.2 8.5 4.5 4.5 0 0 0 7 18z" />
        </svg>
      );
    case "info":
      return (
        <svg {...common} aria-hidden="true">
          <circle cx="12" cy="12" r="9" />
          <path d="M12 11v5M12 8h.01" />
        </svg>
      );
    case "text":
      return (
        <svg {...common} aria-hidden="true">
          <path d="M5 7h14M5 12h14M5 17h9" />
        </svg>
      );
  }
}

function imageModeLabel(mode: ImageRecognitionMode | undefined): string {
  if (mode === "cloud") {
    return "云端识别";
  }
  if (mode === "off") {
    return "仅 OCR";
  }
  return "本地识别";
}

function textModeLabel(mode: TextEmbeddingMode | undefined): string {
  return mode === "cloud" ? "云端" : "本地";
}

function formatDate(ms: number | null | undefined): string {
  if (!ms) {
    return "—";
  }
  return new Date(ms).toLocaleDateString("zh-CN", {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
  });
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) {
    return `${bytes} B`;
  }
  if (bytes < 1024 * 1024) {
    return `${(bytes / 1024).toFixed(1)} KB`;
  }
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

function watchActivityText(status: WatchStatus | undefined): string | null {
  if (!status) {
    return null;
  }
  if (status.message) {
    return status.message;
  }
  if (status.updatedFiles > 0 && status.removedFiles > 0) {
    return `已自动更新 ${status.updatedFiles} 个文件，清理 ${status.removedFiles} 个`;
  }
  if (status.updatedFiles > 0) {
    return `已自动更新 ${status.updatedFiles} 个文件`;
  }
  if (status.removedFiles > 0) {
    return `已自动清理 ${status.removedFiles} 个失效文件`;
  }
  return null;
}

function escapeRegExp(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function highlightSnippet(snippet: string, query: string): ReactNode {
  const terms = Array.from(new Set(query.trim().split(/\s+/).filter(Boolean))).sort(
    (left, right) => right.length - left.length,
  );
  if (terms.length === 0 || !snippet) {
    return snippet;
  }
  const pattern = new RegExp(`(${terms.map(escapeRegExp).join("|")})`, "gi");
  const parts = snippet.split(pattern);
  return parts.map((part, index) =>
    index % 2 === 1 ? <mark key={index}>{part}</mark> : <span key={index}>{part}</span>,
  );
}

export default function App() {
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
  const [query, setQuery] = useState("");
  const [resultQuery, setResultQuery] = useState("");
  const [results, setResults] = useState<SearchResult[] | null>(null);
  const [searching, setSearching] = useState(false);
  const [progress, setProgress] = useState<IndexProgress | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsMode, setSettingsMode] =
    useState<ImageRecognitionMode>("local");
  const [cloudEndpoint, setCloudEndpoint] = useState("");
  const [cloudModel, setCloudModel] = useState("");
  const [cloudKey, setCloudKey] = useState("");
  const [settingsError, setSettingsError] = useState<string | null>(null);
  const [savingSettings, setSavingSettings] = useState(false);
  const [textSettingsOpen, setTextSettingsOpen] = useState(false);
  const [textSettingsMode, setTextSettingsMode] =
    useState<TextEmbeddingMode>("local");
  const [textCloudEndpoint, setTextCloudEndpoint] = useState("");
  const [textCloudModel, setTextCloudModel] = useState("");
  const [textCloudKey, setTextCloudKey] = useState("");
  const [textSettingsError, setTextSettingsError] = useState<string | null>(null);
  const [savingTextSettings, setSavingTextSettings] = useState(false);
  const [aboutOpen, setAboutOpen] = useState(false);
  const [aboutError, setAboutError] = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const backdropPointerDownRef = useRef(false);
  const queryRef = useRef("");
  queryRef.current = query;

  const refresh = useCallback(async () => {
    try {
      setSnapshot(await api.snapshot());
    } catch (err) {
      setError(errorText(err));
    }
  }, []);

  const runSearch = useCallback(async (text: string) => {
    const trimmed = text.trim();
    if (!trimmed) {
      setResults(null);
      setResultQuery("");
      return;
    }
    setSearching(true);
    setError(null);
    try {
      const found = await api.search(trimmed);
      setResults(found);
      setResultQuery(trimmed);
    } catch (err) {
      setError(errorText(err));
    } finally {
      setSearching(false);
    }
  }, []);

  useEffect(() => {
    void refresh();
    let disposed = false;
    const unlisteners: UnlistenFn[] = [];

    void (async () => {
      try {
        const offProgress = await listen<IndexProgress>("index://progress", (event) =>
          setProgress(event.payload),
        );
        const offDone = await listen<IndexSummary>("index://done", (event) => {
          setProgress(null);
          const removed = event.payload.removedFiles
            ? `，清理 ${event.payload.removedFiles} 个失效文件`
            : "";
          setNotice(
            `索引完成：新增或更新 ${event.payload.indexedFiles} 个文件${removed}，共 ${event.payload.totalChunks} 个片段。`,
          );
          void refresh();
          const current = queryRef.current.trim();
          if (current) {
            void runSearch(current);
          }
        });
        const offError = await listen<string>("index://error", (event) => {
          setProgress(null);
          setError(`索引失败：${event.payload}`);
          void refresh();
        });
        const offWatchStatus = await listen<WatchStatus>("watch://status", (event) => {
          setSnapshot((current) =>
            current ? { ...current, watch: event.payload } : current,
          );
        });
        const offWatchUpdated = await listen<IndexSummary>("watch://updated", () => {
          void refresh();
          const current = queryRef.current.trim();
          if (current) {
            void runSearch(current);
          }
        });

        if (disposed) {
          offProgress();
          offDone();
          offError();
          offWatchStatus();
          offWatchUpdated();
        } else {
          unlisteners.push(
            offProgress,
            offDone,
            offError,
            offWatchStatus,
            offWatchUpdated,
          );
          void refresh();
        }
      } catch (err) {
        if (!disposed) {
          setError(errorText(err));
        }
      }
    })();

    return () => {
      disposed = true;
      for (const unlisten of unlisteners) {
        unlisten();
      }
    };
  }, [refresh, runSearch]);

  useEffect(() => {
    function handleKeyDown(event: KeyboardEvent) {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        inputRef.current?.focus();
        inputRef.current?.select();
      }
    }
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, []);

  const roots = snapshot?.roots ?? [];
  const isIndexing = Boolean(snapshot?.isIndexing || progress);
  const watchStatus = snapshot?.watch;
  const watchUpdating = watchStatus?.state === "updating";
  const isBusy = isIndexing || watchUpdating;
  const watchActivity = watchActivityText(watchStatus);
  const imageSettings = snapshot?.imageRecognition;
  const cloudRecognition = imageSettings?.mode === "cloud";
  const textSettings = snapshot?.textEmbedding;
  const cloudText = textSettings?.mode === "cloud";
  const cloudParts = [
    cloudRecognition ? "图片" : null,
    cloudText ? "文档文本片段和搜索词" : null,
  ].filter((item): item is string => Boolean(item));
  const anyCloud = cloudParts.length > 0;
  const indexingPercent =
    progress && progress.phase === "indexing" && progress.totalFiles > 0
      ? Math.min(100, Math.round((progress.processedFiles / progress.totalFiles) * 100))
      : null;
  const currentResults = results ?? [];

  async function handleAddRoot() {
    setError(null);
    setNotice(null);
    try {
      const folders = await pickFolders();
      if (folders.length === 0) {
        return;
      }
      setBusy(true);
      let nextSnapshot: Snapshot | null = null;
      for (const folder of folders) {
        nextSnapshot = await api.addRoot(folder);
      }
      if (nextSnapshot) {
        setSnapshot(nextSnapshot);
      }
      await api.startIndex();
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleIndex() {
    setError(null);
    setNotice(null);
    try {
      await api.startIndex();
    } catch (err) {
      setError(errorText(err));
    }
  }

  async function handleRemoveRoot(path: string) {
    const confirmed = window.confirm(
      `不再索引这个文件夹？\n${path}\n\n该文件夹下由寻迹建立的索引会被移除，原始文件不会被删除。`,
    );
    if (!confirmed) {
      return;
    }
    setError(null);
    try {
      setSnapshot(await api.removeRoot(path));
      setResults(null);
      setResultQuery("");
      setNotice("已移除索引文件夹，原始文件保持不变。");
    } catch (err) {
      setError(errorText(err));
    }
  }

  function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    void runSearch(query);
  }

  function handleExample(example: string) {
    setQuery(example);
    void runSearch(example);
  }

  async function handleOpen(path: string) {
    try {
      await api.openFile(path);
    } catch (err) {
      setError(errorText(err));
    }
  }

  async function handleReveal(path: string) {
    try {
      await api.revealFile(path);
    } catch (err) {
      setError(errorText(err));
    }
  }

  async function handleOpenUrl(url: string) {
    try {
      setAboutError(null);
      await api.openUrl(url);
    } catch (err) {
      setAboutError(errorText(err));
    }
  }

  function openAbout() {
    setAboutError(null);
    setAboutOpen(true);
  }

  function openSettings() {
    const current = snapshot?.imageRecognition;
    if (!current) {
      return;
    }
    setSettingsMode(current.mode);
    setCloudEndpoint(current.cloudEndpoint);
    setCloudModel(current.cloudModel);
    setCloudKey("");
    setSettingsError(null);
    setSettingsOpen(true);
  }

  async function handleSaveSettings() {
    if (!snapshot) {
      return;
    }
    setSavingSettings(true);
    setSettingsError(null);
    try {
      const nextSnapshot = await api.updateImageSettings({
        mode: settingsMode,
        cloudEndpoint,
        cloudModel,
        cloudApiKey: cloudKey.trim() || null,
      });
      setSnapshot(nextSnapshot);
      setSettingsOpen(false);
      setNotice(
        `图片识别已设为「${imageModeLabel(settingsMode)}」，正在重新识别图片。`,
      );
      if (nextSnapshot.roots.length > 0) {
        try {
          await api.startIndex();
        } catch (indexError) {
          setNotice("图片识别设置已保存，请点击“重新扫描”完成图片索引。");
          setError(errorText(indexError));
        }
      }
    } catch (err) {
      setSettingsError(errorText(err));
    } finally {
      setSavingSettings(false);
    }
  }

  function openTextSettings() {
    const current = snapshot?.textEmbedding;
    if (!current) {
      return;
    }
    setTextSettingsMode(current.mode);
    setTextCloudEndpoint(current.cloudEndpoint);
    setTextCloudModel(current.cloudModel);
    setTextCloudKey("");
    setTextSettingsError(null);
    setTextSettingsOpen(true);
  }

  async function handleSaveTextSettings() {
    if (!snapshot) {
      return;
    }
    setSavingTextSettings(true);
    setTextSettingsError(null);
    try {
      const nextSnapshot = await api.updateTextEmbeddingSettings({
        mode: textSettingsMode,
        cloudEndpoint: textCloudEndpoint,
        cloudModel: textCloudModel,
        cloudApiKey: textCloudKey.trim() || null,
      });
      setSnapshot(nextSnapshot);
      setTextSettingsOpen(false);
      setNotice(`文本语义已设为「${textModeLabel(textSettingsMode)}」，正在应用设置。`);
      if (nextSnapshot.roots.length > 0) {
        try {
          await api.startIndex();
        } catch (indexError) {
          setNotice("文本语义设置已保存，请点击“重新扫描”完成索引。");
          setError(errorText(indexError));
        }
      }
    } catch (err) {
      setTextSettingsError(errorText(err));
    } finally {
      setSavingTextSettings(false);
    }
  }

  return (
    <div className="app-shell">
      <aside className="sidebar">
        <div className="brand">
          <div className="brand-mark">
            <Icon name="search" size={20} />
          </div>
          <div>
            <div className="brand-name">寻迹</div>
            <div className="brand-sub">本地文件搜索</div>
          </div>
        </div>

        <button
          className="add-root-btn"
          onClick={() => void handleAddRoot()}
          disabled={busy || isBusy}
        >
          <Icon name="plus" size={16} />
          添加文件夹
        </button>

        <button
          className="settings-entry"
          onClick={openTextSettings}
          disabled={!snapshot || isBusy}
        >
          <Icon name="text" size={15} />
          <span>文本语义</span>
          <span className="settings-entry-value">
            {textModeLabel(textSettings?.mode)}
          </span>
        </button>

        <button
          className="settings-entry"
          onClick={openSettings}
          disabled={!snapshot || isBusy}
        >
          <Icon name="settings" size={15} />
          <span>图片识别</span>
          <span className="settings-entry-value">
            {imageModeLabel(imageSettings?.mode)}
          </span>
        </button>

        <button className="settings-entry" onClick={openAbout}>
          <Icon name="info" size={15} />
          <span>关于</span>
        </button>

        <div className="sidebar-section">
          <div className="sidebar-label">索引范围</div>
          {roots.length === 0 ? (
            <p className="sidebar-empty">
              还没有文件夹。选择文档、项目或下载目录开始。
            </p>
          ) : (
            <ul className="root-list">
              {roots.map((root) => (
                <li key={root.path} className="root-item">
                  <span className="root-icon">
                    <Icon name="folder" size={15} />
                  </span>
                  <span className="root-path" title={root.path}>
                    {root.path}
                  </span>
                  <button
                    className="root-remove"
                    title="移除这个文件夹"
                    aria-label={`移除 ${root.path}`}
                    onClick={() => void handleRemoveRoot(root.path)}
                    disabled={isBusy}
                  >
                    <Icon name="trash" size={14} />
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>

        <div className={`privacy-card${anyCloud ? " cloud" : ""}`}>
          <div className="privacy-title">
            <Icon name={anyCloud ? "cloud" : "lock"} size={14} />
            {anyCloud ? "云端 AI 已开启" : "数据只在本机"}
          </div>
          <p>
            {anyCloud
              ? `${cloudParts.join("、")}会发送到你配置的云端服务；其余内容仍在本机处理。`
              : "不上传、不需要账号，也不会把文件内容发送到任何服务器。"}
          </p>
        </div>
      </aside>

      <main className="main-panel">
        <div className="topline">
          <div>
            <div className="eyebrow">LOCAL · PRIVATE · FAST</div>
            <h1>找到你记得、但想不起名字的文件</h1>
          </div>
          <div className="topline-status">
            {snapshot && (
              <>
                <span
                  className="status-dot"
                  data-active={isBusy ? "true" : undefined}
                />
                {isIndexing
                  ? "正在建立索引"
                  : watchUpdating
                    ? `正在同步 ${watchStatus?.pendingFiles ?? 0} 个文件`
                    : watchStatus?.watchedRoots
                      ? `自动监听中${snapshot.lastIndexedAt ? ` · 最近索引 ${formatDate(snapshot.lastIndexedAt)}` : ""}`
                      : snapshot.lastIndexedAt
                        ? `最近索引 ${formatDate(snapshot.lastIndexedAt)}`
                        : "等待首次索引"}
              </>
            )}
          </div>
        </div>

        <form className="search-form" onSubmit={handleSubmit}>
          <span className="search-icon">
            <Icon name="search" size={20} />
          </span>
          <input
            ref={inputRef}
            className="search-input"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder="搜索文件名、内容，或描述你记得的线索，例如：今年的文件、上个月的报价单"
            autoFocus
            disabled={roots.length === 0}
            aria-label="搜索文件"
          />
          <span className="search-shortcut">Ctrl K</span>
          <button
            className="search-submit"
            type="submit"
            disabled={roots.length === 0 || searching}
          >
            {searching ? "搜索中…" : "搜索"}
          </button>
        </form>
        <div className="search-hint">
          支持按时间、文件类型、关键词和语义线索搜索；图片与扫描版 PDF 支持本地 OCR 文字识别。
        </div>

        {error && (
          <div className="banner error" role="alert">
            <span>{error}</span>
            <button onClick={() => setError(null)} aria-label="关闭错误提示">
              ×
            </button>
          </div>
        )}
        {notice && (
          <div className="banner notice">
            <span>{notice}</span>
            <button onClick={() => setNotice(null)} aria-label="关闭提示">
              ×
            </button>
          </div>
        )}

        {isIndexing && (
          <div className="progress-card">
            <div className="progress-head">
              <div className="progress-title">
                <Icon name="refresh" size={16} />
                {progress?.phase === "scanning" ? "正在扫描文件夹" : "正在建立索引"}
              </div>
              <div className="progress-count">
                {progress && progress.phase === "indexing" && progress.totalFiles > 0
                  ? `${progress.processedFiles} / ${progress.totalFiles}`
                  : "准备中…"}
              </div>
            </div>
            <div
              className="progress-track"
              data-indeterminate={indexingPercent === null ? "true" : undefined}
            >
              {indexingPercent !== null && (
                <div
                  className="progress-fill"
                  style={{ width: `${indexingPercent}%` }}
                />
              )}
            </div>
            <div className="progress-detail">
              {progress?.currentFile ?? "正在读取文件夹…"}
            </div>
          </div>
        )}

        {snapshot && roots.length > 0 && (
          <div className="stats-bar">
            <div className="stat">
              <span className="stat-value">
                {snapshot.indexedFiles.toLocaleString("zh-CN")}
              </span>
              <span className="stat-label">已索引文件</span>
            </div>
            <div className="stat">
              <span className="stat-value">
                {snapshot.totalChunks.toLocaleString("zh-CN")}
              </span>
              <span className="stat-label">可搜索片段</span>
            </div>
            <div className="stat">
              <span className="stat-value">
                {snapshot.errorFiles + snapshot.emptyFiles}
              </span>
              <span className="stat-label">跳过或失败</span>
            </div>
            {watchActivity && (
              <span
                className="watch-meta"
                data-warning={watchStatus?.message ? "true" : undefined}
                title={watchActivity}
              >
                {watchActivity}
              </span>
            )}
            <button
              className="ghost-btn"
              onClick={() => void handleIndex()}
              disabled={isBusy}
            >
              <Icon name="refresh" size={14} />
              {snapshot.lastIndexedAt ? "重新扫描" : "开始索引"}
            </button>
          </div>
        )}

        {roots.length === 0 ? (
          <section className="hero">
            <div className="hero-icon">
              <Icon name="spark" size={26} />
            </div>
            <h2>先把文件夹交给寻迹</h2>
            <p>
              选几个常用的目录，寻迹会在本机读取并建立索引。你可以随时移除，原始文件不会被修改。
            </p>
            <button
              className="hero-btn"
              onClick={() => void handleAddRoot()}
              disabled={busy}
            >
              <Icon name="folder" size={18} />
              选择文件夹
            </button>
            <div className="format-chips">
              {(
                snapshot?.supportedExtensions ?? [
                  "pdf",
                  "docx",
                  "xlsx",
                  "xls",
                  "pptx",
                  "txt",
                  "md",
                ]
              ).map((ext) => (
                <span key={ext}>.{ext}</span>
              ))}
            </div>
          </section>
        ) : (
          <section className="results-area">
            {results !== null ? (
              <>
                <div className="results-head">
                  <div>
                    <h2>
                      {currentResults.length > 0
                        ? `找到 ${currentResults.length} 个文件`
                        : "没有找到匹配的文件"}
                    </h2>
                    <p>搜索：{resultQuery}</p>
                  </div>
                  {searching && <span className="results-loading">搜索中…</span>}
                </div>
                {currentResults.length === 0 ? (
                  <div className="empty-result">
                    <p>可以换一种说法，或者换几个更具体的关键词。</p>
                    <div className="example-chips">
                      {EXAMPLE_QUERIES.map((example) => (
                        <button
                          key={example}
                          onClick={() => handleExample(example)}
                        >
                          {example}
                        </button>
                      ))}
                    </div>
                  </div>
                ) : (
                  <div className="results-list">
                    {currentResults.map((result) => (
                      <article
                        key={result.path}
                        className="result-card"
                        onDoubleClick={() => void handleOpen(result.path)}
                      >
                        <div className="file-badge">
                          {(result.ext || "file").toUpperCase().slice(0, 4)}
                        </div>
                        <div className="result-body">
                          <div className="result-head">
                            <h3 title={result.name}>
                              {highlightSnippet(result.name, resultQuery)}
                            </h3>
                            <span className="result-meta">
                              {formatBytes(result.size)} ·{" "}
                              {formatDate(result.modified)}
                              {result.page ? ` · 第 ${result.page} 页` : ""}
                              {result.matches > 1
                                ? ` · ${result.matches} 处匹配`
                                : ""}
                            </span>
                          </div>
                          <p className="result-path" title={result.path}>
                            {result.path}
                          </p>
                          <p className="snippet">
                            {highlightSnippet(result.snippet, resultQuery)}
                          </p>
                        </div>
                        <div className="result-actions">
                          <button
                            className="action-btn primary"
                            onClick={() => void handleOpen(result.path)}
                          >
                            <Icon name="open" size={14} />
                            打开
                          </button>
                          <button
                            className="action-btn"
                            onClick={() => void handleReveal(result.path)}
                          >
                            <Icon name="locate" size={14} />
                            定位
                          </button>
                        </div>
                      </article>
                    ))}
                  </div>
                )}
              </>
            ) : (
              <div className="search-start">
                <div className="search-start-icon">
                  <Icon name="search" size={22} />
                </div>
                <h2>
                  {isIndexing
                    ? "索引建立中，也可以先搜索"
                    : snapshot?.lastIndexedAt
                      ? "搜索框已经准备好了"
                      : "还没有索引，先开始第一次扫描"}
                </h2>
                <p>
                  {snapshot?.lastIndexedAt
                    ? "输入文件名、正文里的关键词，或者你记得的那句话。"
                    : "点击上方“开始索引”，寻迹会读取已添加文件夹中支持的文档。"}
                </p>
                {snapshot?.lastIndexedAt ? (
                  <div className="example-chips">
                    {EXAMPLE_QUERIES.map((example) => (
                      <button
                        key={example}
                        onClick={() => handleExample(example)}
                      >
                        试试“{example}”
                      </button>
                    ))}
                  </div>
                ) : null}
              </div>
            )}
          </section>
        )}
      </main>
      {settingsOpen && (
        <div
          className="modal-backdrop"
          role="presentation"
          onPointerDown={(event) => {
            backdropPointerDownRef.current =
              event.target === event.currentTarget;
          }}
          onClick={(event) => {
            const close =
              event.target === event.currentTarget &&
              backdropPointerDownRef.current;
            backdropPointerDownRef.current = false;
            if (close && !savingSettings) {
              setSettingsOpen(false);
            }
          }}
        >
          <div
            className="settings-modal"
            role="dialog"
            aria-modal="true"
            aria-labelledby="image-settings-title"
            onClick={(event) => event.stopPropagation()}
          >
            <div className="settings-head">
              <div>
                <div className="eyebrow">AI · IMAGE</div>
                <h2 id="image-settings-title">图片内容识别</h2>
              </div>
              <button
                className="modal-close"
                type="button"
                aria-label="关闭图片识别设置"
                disabled={savingSettings}
                onClick={() => setSettingsOpen(false)}
              >
                ×
              </button>
            </div>
            <p className="settings-lead">
              选择如何理解图片内容。保存后会自动重新扫描，只重新处理图片；文字文档不受影响。
            </p>
            <div className="settings-choices">
              <label
                className={`settings-choice${settingsMode === "local" ? " selected" : ""}`}
              >
                <input
                  type="radio"
                  name="image-recognition-mode"
                  checked={settingsMode === "local"}
                  onChange={() => setSettingsMode("local")}
                  disabled={savingSettings}
                />
                <span>
                  <strong>本地语义识别（推荐）</strong>
                  <p>
                    内置中文多模态模型，把图片画面编码成向量。用“猫”“雪山湖边”“聊天截图”这类中文描述就能搜图。完全离线，不生成文字描述。
                  </p>
                </span>
              </label>
              <label
                className={`settings-choice${settingsMode === "cloud" ? " selected" : ""}`}
              >
                <input
                  type="radio"
                  name="image-recognition-mode"
                  checked={settingsMode === "cloud"}
                  onChange={() => setSettingsMode("cloud")}
                  disabled={savingSettings}
                />
                <span>
                  <strong>云端视觉识别</strong>
                  <p>
                    调用 OpenAI 兼容的视觉模型，生成中文图片描述并写入全文索引。识别效果通常更好，但图片会上传到云端。
                  </p>
                </span>
              </label>
              <label
                className={`settings-choice${settingsMode === "off" ? " selected" : ""}`}
              >
                <input
                  type="radio"
                  name="image-recognition-mode"
                  checked={settingsMode === "off"}
                  onChange={() => setSettingsMode("off")}
                  disabled={savingSettings}
                />
                <span>
                  <strong>关闭图片内容识别</strong>
                  <p>只保留 OCR 和文件名搜索，不进行图片画面理解。</p>
                </span>
              </label>
            </div>
            {settingsMode === "cloud" && (
              <div className="settings-cloud">
                <label className="settings-field">
                  API 地址
                  <input
                    value={cloudEndpoint}
                    onChange={(event) => setCloudEndpoint(event.target.value)}
                    placeholder="https://dashscope.aliyuncs.com/compatible-mode/v1"
                    spellCheck={false}
                    autoComplete="off"
                  />
                </label>
                <div className="settings-hint">
                  填写 OpenAI 兼容接口的 Base URL，程序会调用它的 /chat/completions。
                </div>
                <label className="settings-field">
                  模型名称
                  <input
                    value={cloudModel}
                    onChange={(event) => setCloudModel(event.target.value)}
                    placeholder="qwen-vl-plus"
                    spellCheck={false}
                    autoComplete="off"
                  />
                </label>
                <label className="settings-field">
                  API Key
                  <input
                    type="password"
                    value={cloudKey}
                    onChange={(event) => setCloudKey(event.target.value)}
                    placeholder={
                      imageSettings?.cloudApiKeySet
                        ? "已保存，留空保持不变"
                        : "请输入 API Key"
                    }
                    autoComplete="off"
                  />
                </label>
                <div className="settings-warning">
                  开启后，图片会发送到你填写的云端服务。API Key 只保存在本机数据库中，请确认你信任该服务。
                </div>
              </div>
            )}
            <p className="settings-note">
              保存后会立即重新识别所有图片；图片较多或使用云端模式时会需要一些时间，云端模式可能产生 API 调用费用。
            </p>
            {settingsError && (
              <div className="settings-error" role="alert">
                {settingsError}
              </div>
            )}
            <div className="settings-actions">
              <button
                className="ghost-btn modal-cancel"
                type="button"
                onClick={() => setSettingsOpen(false)}
                disabled={savingSettings}
              >
                取消
              </button>
              <button
                className="settings-save"
                type="button"
                onClick={() => void handleSaveSettings()}
                disabled={
                  savingSettings ||
                  isBusy ||
                  (settingsMode === "cloud" &&
                    !imageSettings?.cloudApiKeySet &&
                    !cloudKey.trim())
                }
              >
                {savingSettings ? "保存中…" : "保存并重新识别"}
              </button>
            </div>
          </div>
        </div>
      )}
      {textSettingsOpen && (
        <div
          className="modal-backdrop"
          role="presentation"
          onPointerDown={(event) => {
            backdropPointerDownRef.current =
              event.target === event.currentTarget;
          }}
          onClick={(event) => {
            const close =
              event.target === event.currentTarget &&
              backdropPointerDownRef.current;
            backdropPointerDownRef.current = false;
            if (close && !savingTextSettings) {
              setTextSettingsOpen(false);
            }
          }}
        >
          <div
            className="settings-modal"
            role="dialog"
            aria-modal="true"
            aria-labelledby="text-settings-title"
            onClick={(event) => event.stopPropagation()}
          >
            <div className="settings-head">
              <div>
                <div className="eyebrow">TEXT · SEMANTIC</div>
                <h2 id="text-settings-title">文本语义向量</h2>
              </div>
              <button
                className="modal-close"
                type="button"
                aria-label="关闭文本语义设置"
                disabled={savingTextSettings}
                onClick={() => setTextSettingsOpen(false)}
              >
                ×
              </button>
            </div>
            <p className="settings-lead">
              选择如何为文档文本生成语义向量。云端模式适合配置较低或没有独立显卡的电脑；切换模式会清空索引并重新扫描所有文件。
            </p>
            <div className="settings-choices">
              <label
                className={`settings-choice${textSettingsMode === "local" ? " selected" : ""}`}
              >
                <input
                  type="radio"
                  name="text-embedding-mode"
                  checked={textSettingsMode === "local"}
                  onChange={() => setTextSettingsMode("local")}
                  disabled={savingTextSettings}
                />
                <span>
                  <strong>本地语义（默认）</strong>
                  <p>
                    使用本机模型生成文本向量，不联网，但占用 CPU 和内存，速度取决于电脑配置。
                  </p>
                </span>
              </label>
              <label
                className={`settings-choice${textSettingsMode === "cloud" ? " selected" : ""}`}
              >
                <input
                  type="radio"
                  name="text-embedding-mode"
                  checked={textSettingsMode === "cloud"}
                  onChange={() => setTextSettingsMode("cloud")}
                  disabled={savingTextSettings}
                />
                <span>
                  <strong>云端语义</strong>
                  <p>
                    调用 OpenAI 兼容的 /embeddings 接口，为文本片段和搜索词生成向量。适合低配电脑；文本片段和搜索词会发送到云端。
                  </p>
                </span>
              </label>
            </div>
            {textSettingsMode === "cloud" && (
              <div className="settings-cloud">
                <label className="settings-field">
                  API 地址
                  <input
                    value={textCloudEndpoint}
                    onChange={(event) => setTextCloudEndpoint(event.target.value)}
                    placeholder="https://dashscope.aliyuncs.com/compatible-mode/v1"
                    spellCheck={false}
                    autoComplete="off"
                  />
                </label>
                <div className="settings-hint">
                  填写 OpenAI 兼容接口的 Base URL；请使用 API Key 所属控制台显示的地址（业务空间专属 Key 需使用专属域名）。DeepSeek 官方 API 暂不支持 Embedding。
                </div>
                <label className="settings-field">
                  Embedding 模型
                  <input
                    value={textCloudModel}
                    onChange={(event) => setTextCloudModel(event.target.value)}
                    placeholder="text-embedding-v3"
                    spellCheck={false}
                    autoComplete="off"
                  />
                </label>
                <label className="settings-field">
                  API Key
                  <input
                    type="password"
                    value={textCloudKey}
                    onChange={(event) => setTextCloudKey(event.target.value)}
                    placeholder={
                      textSettings?.cloudApiKeySet
                        ? "已保存，留空保持不变"
                        : "请输入 API Key"
                    }
                    autoComplete="off"
                  />
                </label>
                <div className="settings-warning">
                  开启后，文档正文片段（包括 OCR 文本和图片描述）和搜索词会发送到你填写的云端服务。API Key 只保存在本机数据库中。
                </div>
              </div>
            )}
            <p className="settings-note">
              切换本地/云端模式或更换云端接口/模型会清空当前索引并重新扫描所有文件；如果图片识别也使用云端模式，重新索引时会产生新的云端调用。
            </p>
            {textSettingsError && (
              <div className="settings-error" role="alert">
                {textSettingsError}
              </div>
            )}
            <div className="settings-actions">
              <button
                className="ghost-btn modal-cancel"
                type="button"
                onClick={() => setTextSettingsOpen(false)}
                disabled={savingTextSettings}
              >
                取消
              </button>
              <button
                className="settings-save"
                type="button"
                onClick={() => void handleSaveTextSettings()}
                disabled={
                  savingTextSettings ||
                  isBusy ||
                  (textSettingsMode === "cloud" &&
                    !textSettings?.cloudApiKeySet &&
                    !textCloudKey.trim())
                }
              >
                {savingTextSettings ? "保存中…" : "保存并重新索引"}
              </button>
            </div>
          </div>
        </div>
      )}
      {aboutOpen && (
        <div
          className="modal-backdrop"
          role="presentation"
          onPointerDown={(event) => {
            backdropPointerDownRef.current =
              event.target === event.currentTarget;
          }}
          onClick={(event) => {
            const close =
              event.target === event.currentTarget &&
              backdropPointerDownRef.current;
            backdropPointerDownRef.current = false;
            if (close) {
              setAboutOpen(false);
            }
          }}
        >
          <div
            className="settings-modal about-modal"
            role="dialog"
            aria-modal="true"
            aria-labelledby="about-title"
            onClick={(event) => event.stopPropagation()}
          >
            <div className="settings-head">
              <div>
                <div className="eyebrow">ABOUT · V0.1.0</div>
                <h2 id="about-title">关于寻迹</h2>
              </div>
              <button
                className="modal-close"
                type="button"
                aria-label="关闭关于"
                onClick={() => setAboutOpen(false)}
              >
                ×
              </button>
            </div>
            <p className="settings-lead">本地文件搜索 · Windows</p>

            <section className="about-card">
              <h3 className="about-card-title">
                <span className="about-accent" />
                项目初衷
              </h3>
              <p>
                找文件本来不该是一件费劲的事。寻迹希望把电脑里的文档、图片和文字收拢到一个快速的本地入口里，让你记得什么，就能搜到什么。
              </p>
              <p>
                本项目免费使用，仅供个人、学习、公益等非商业用途，禁止任何形式的商业用途。请合理使用，不要用于侵犯他人隐私或违反法律法规的行为。
              </p>
            </section>

            <section className="about-card">
              <h3 className="about-card-title">
                <span className="about-accent" />
                作者
              </h3>
              <button
                className="about-author"
                type="button"
                onClick={() => void handleOpenUrl(AUTHOR_URL)}
              >
                zhumeng-111
              </button>
              <p>
                寻迹由 zhumeng-111 开发和维护。遇到问题或有功能建议，欢迎在 GitHub 上反馈。
              </p>
            </section>

            <section className="about-card about-donate">
              <div>
                <h3 className="about-card-title">
                  <span className="about-accent" />
                  请作者喝杯咖啡
                </h3>
                <p>
                  寻迹免费、没有广告，也没有商业化打算。如果它帮你省下了找文件的时间，欢迎扫码请作者喝杯咖啡。
                </p>
              </div>
              <div className="about-qr-card">
                <div className="about-qr-label">微信支付</div>
                <img className="about-qr" src="/donate-qr.png" alt="作者收款码" />
              </div>
            </section>

            <section className="about-card">
              <h3 className="about-card-title">
                <span className="about-accent" />
                仓库地址
              </h3>
              <p>如果寻迹对你有帮助，欢迎在 GitHub 点个 Star，或者提交问题和建议。</p>
              <button
                className="about-repo-url"
                type="button"
                onClick={() => void handleOpenUrl(REPO_URL)}
              >
                {REPO_URL.replace("https://", "")}
              </button>
              <div className="about-actions">
                <button
                  className="about-action primary"
                  type="button"
                  onClick={() => void handleOpenUrl(REPO_URL)}
                >
                  去 GitHub 点个 Star
                </button>
                <button
                  className="about-action"
                  type="button"
                  onClick={() => void handleOpenUrl(ISSUES_URL)}
                >
                  反馈问题
                </button>
              </div>
            </section>

            {aboutError && (
              <div className="settings-error" role="alert">
                {aboutError}
              </div>
            )}
            <p className="about-license">
              许可证：PolyForm Noncommercial License 1.0.0，非商业用途可自由使用、修改和分发。
              <button
                className="about-license-link"
                type="button"
                onClick={() => void handleOpenUrl(LICENSE_URL)}
              >
                查看许可证
              </button>
            </p>
          </div>
        </div>
      )}
    </div>
  );
}
