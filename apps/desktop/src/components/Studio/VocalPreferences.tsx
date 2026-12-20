import { failureFeedback } from "../../i18n/failure.ts";
import { tr } from "../../i18n/index.ts";
import { open as openDirectory } from "@tauri-apps/plugin-dialog";
import { ChevronRight, Copy, FolderOpen, Plus, RefreshCw, Trash2 } from "lucide-react";
import { copyText, item, openMenu } from "./menuActions";
import { fileActions } from "./fileMenus";
import { useEffect, useState } from "react";
import { bridge, isTauriRuntime } from "../../services/bridge";
import { useProjectStore } from "../../store/projectStore";
import type { AppSettingsSnapshot, VocalCatalogItem, VocalVoiceType } from "../../types/schema";
import { Select } from "./Select";
import { Switch } from "./Switch";

const voiceTypeLabels: Record<VocalVoiceType, string> = {
  get female() { return tr("voices.female"); },
  get male() { return tr("voices.male"); },
  get androgynous() { return tr("voices.neutral"); },
  get variable() { return tr("voices.multiple"); },
};

export function VocalPreferences({ snapshot }: { snapshot: AppSettingsSnapshot }) {
  const voices = useProjectStore((state) => state.vocalVoices);
  const refreshing = useProjectStore((state) => state.isRefreshingVocalVoices);
  const voicesError = useProjectStore((state) => state.vocalVoicesError);
  const { settings } = snapshot;
  const savedPaths = settings.paths.diffsinger_search_paths ?? [];
  const savedIncludeDefaults = settings.paths.include_default_diffsinger_paths ?? true;
  const [paths, setPaths] = useState<string[]>(savedPaths);
  const [includeDefaults, setIncludeDefaults] = useState(savedIncludeDefaults);
  const [newPath, setNewPath] = useState("");
  const [query, setQuery] = useState("");
  const [pending, setPending] = useState(false);
  const [feedback, setFeedback] = useState<{ text: string; error?: boolean }>();
  const [catalog, setCatalog] = useState<VocalCatalogItem[]>([]);
  const [catalogError, setCatalogError] = useState(false);
  const [catalogQuery, setCatalogQuery] = useState("");
  const [catalogLanguage, setCatalogLanguage] = useState("");
  const [catalogVoiceType, setCatalogVoiceType] = useState("");
  const [singleLanguage, setSingleLanguage] = useState(false);

  useEffect(() => {
    let active = true;
    void bridge.vocalOperation({ type: "voice_catalog" }).then(
      (reply) => {
        if (active) setCatalog(reply.catalog ?? []);
      },
      () => {
        if (active) setCatalogError(true);
      }
    );
    return () => {
      active = false;
    };
  }, []);

  const dirty =
    includeDefaults !== savedIncludeDefaults ||
    paths.length !== savedPaths.length ||
    paths.some((item, idx) => item !== savedPaths[idx]);

  const available = new Set(voices.map((singer) => singer.voice.voice_id));
  const catalogSearch = catalogQuery.trim().toLowerCase();
  const catalogItems = catalog.filter(
    (item) =>
      (!catalogLanguage || item.languages.includes(catalogLanguage)) &&
      (!catalogVoiceType || item.voice_type === catalogVoiceType) &&
      (!singleLanguage || item.monolingual) &&
      (!catalogSearch || `${item.name} ${item.id} ${item.languages.join(" ")}`.toLowerCase().includes(catalogSearch))
  );
  const busy = pending || refreshing;
  const search = query.trim().toLowerCase();
  const filtered = voices.filter((item) =>
    [
      item.name,
      item.voice.voice_id,
      ...item.supported_languages,
      item.voice_type ? voiceTypeLabels[item.voice_type] : "",
      item.path ?? "",
    ].some((value) => value.toLowerCase().includes(search))
  );

  function pushPath(raw: string) {
    const cleaned = raw.trim().replace(/^["']+|["']+$/g, "").trim();
    if (!cleaned || busy) return;
    if (!paths.some((existing) => existing.toLowerCase() === cleaned.toLowerCase())) {
      setPaths([...paths, cleaned]);
    }
    setFeedback(undefined);
  }

  function addPath() {
    pushPath(newPath);
    setNewPath("");
  }

  async function browseDirectory() {
    if (busy || !isTauriRuntime()) return;
    try {
      const picked = await openDirectory({ directory: true, multiple: false, title: tr("voices.select") });
      if (typeof picked === "string" && picked.trim()) {
        pushPath(picked);
      }
    } catch (error) {
      setFeedback({ text: error instanceof Error ? error.message : String(error), error: true });
    }
  }

  async function save(refresh: boolean) {
    const store = useProjectStore.getState();
    const base = store.settingsSnapshot?.settings;
    if (!base || busy) return;
    setPending(true);
    setFeedback(undefined);
    try {
      const saved = await store.updateSettings({
        ...base,
        paths: { ...base.paths, diffsinger_search_paths: paths, include_default_diffsinger_paths: includeDefaults },
      });
      if (!saved) {
        setFeedback(failureFeedback(useProjectStore.getState().errorMessage, "voices.saveFailed"));
        return;
      }
      if (refresh) {
        const ok = await store.refreshVocalVoices();
        if (!ok) {
          setFeedback(failureFeedback(useProjectStore.getState().vocalVoicesError, "voices.refreshFailed"));
          return;
        }
        const count = useProjectStore.getState().vocalVoices.length;
        setFeedback({ get text() { return tr("voices.found", { count }); } });
      } else {
        setFeedback({ get text() { return tr("voices.saved"); } });
      }
    } finally {
      setPending(false);
    }
  }

  return (
    <div className="set-stack">
      <div className="set-group">
        <div className="set-row">
          <strong className="set-group-title">{tr("voices.title")}</strong>
          {dirty && <span className="badge badge-warn">{tr("common.unsaved")}</span>}
        </div>
        <div className="set-row">
          <div>
            <div className="ui-fw-medium">{tr("voices.includeDefault")}</div>
            <div className="mono ui-fs-2xs ui-text-3">
              {tr("voices.defaultHint")}
            </div>
          </div>
          <Switch
            checked={includeDefaults}
            disabled={busy}
            onChange={(checked) => {
              setIncludeDefaults(checked);
              setFeedback(undefined);
            }}
            aria-label={tr("voices.includeDefault")}
          />
        </div>

        <div className="ui-row set-action-row">
          <input
            className="input-box ui-flex-1"
            aria-label={tr("voices.custom")}
            placeholder={tr("voices.folderHint")}
            value={newPath}
            disabled={busy}
            onChange={(event) => setNewPath(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter" && !event.nativeEvent.isComposing) addPath();
            }}
          />
          {isTauriRuntime() && (
            <button type="button" className="pill-btn" disabled={busy} onClick={() => void browseDirectory()}>
              <FolderOpen size={13} />
              <span>{tr("common.browse")}</span>
            </button>
          )}
          <button type="button" className="pill-btn" disabled={busy || !newPath.trim()} onClick={addPath}>
            <Plus size={13} />
            <span>{tr("storage.addFolder")}</span>
          </button>
        </div>

        {paths.length > 0 && (
          <ul
            className="pref-list"
            aria-label={tr("voices.folders")}
          >
            {paths.map((path) => (
              <li key={path} className="pref-list-card"
                  onContextMenu={event => openMenu(event, [
                    fileActions(path),
                    [item(Trash2, tr("common.remove"), () => {
                      setPaths(paths.filter(existing => existing !== path));
                      setFeedback(undefined);
                    }, { disabled: busy, danger: true })],
                  ])}>
                <code className="mono ui-fs-2xs ui-truncate" title={path}>
                  {path}
                </code>
                <button
                  type="button"
                  className="icon-btn compact danger"
                  title={tr("common.removeFolder", { path })}
                  aria-label={tr("common.removeFolder", { path })}
                  disabled={busy}
                  onClick={() => {
                    setPaths(paths.filter((existing) => existing !== path));
                    setFeedback(undefined);
                  }}
                >
                  <Trash2 size={13} />
                </button>
              </li>
            ))}
          </ul>
        )}

        <div className="ui-row-wrap set-action-row">
          <button type="button" className="pill-btn cta" disabled={busy} onClick={() => void save(true)}>
            <RefreshCw size={13} className={refreshing ? "vocal-spin" : undefined} />
            <span>{refreshing ? tr("common.refreshing") : tr("voices.saveRefresh")}</span>
          </button>
          <button type="button" className="pill-btn" disabled={busy || !dirty} onClick={() => void save(false)}>
            {tr("voices.saveFolders")}
          </button>
          {feedback && !feedback.error && (
            <span className="badge badge-sec" role="status">
              {feedback.text}
            </span>
          )}
        </div>
        {feedback?.error && (
          <div className="studio-notice" data-tone="danger" role="alert">
            {feedback.text}
          </div>
        )}
      </div>

      <div className="set-group">
        <div className="set-row">
          <strong className="ui-fs-sm">{tr("voices.discovered", { count: voices.length })}</strong>
          <button
            type="button"
            className="pill-btn compact"
            disabled={busy}
            title={dirty ? tr("voices.saveFirst") : tr("voices.rescan")}
            onClick={() => void (dirty ? save(true) : useProjectStore.getState().refreshVocalVoices())}
          >
            <RefreshCw size={11.5} className={refreshing ? "vocal-spin" : undefined} />
            <span>{dirty ? tr("voices.refreshSaved") : tr("voices.refresh")}</span>
          </button>
        </div>

        <input
          className="input-box ui-w-full"
          aria-label={tr("voices.filter")}
          placeholder={tr("voices.filterHint")}
          value={query}
          onChange={(event) => setQuery(event.target.value)}
        />

        {voicesError && (
          <div className="studio-notice" data-tone="danger" role="alert">
            {voicesError}
          </div>
        )}

        {filtered.length === 0 ? (
          <p className="studio-empty">
            {voices.length
              ? tr("voices.empty")
              : tr("voices.noBanks")}
          </p>
        ) : (
          <ul
            className="pref-list pref-list-scroll"
            aria-label={tr("voices.installedTitle")}
          >
            {filtered.map((singer) => (
              <li key={singer.voice.voice_id} className="pref-list-card pref-list-card-lg"
                  onContextMenu={event => openMenu(event, [
                    [
                      item(Copy, tr("context.copyName"), () => copyText(singer.name)),
                      item(Copy, tr("context.copyId"), () => copyText(singer.voice.voice_id)),
                    ],
                    singer.path ? fileActions(singer.path) : [],
                  ])}>
                <div className="pref-item-info">
                  <div className="ui-row">
                    <strong className="ui-fs-xs ui-truncate">
                      {singer.name}
                    </strong>
                    <span className="mono ui-fs-2xs ui-text-3">
                      {singer.voice.voice_id}
                    </span>
                  </div>
                  {singer.path && (
                    <code
                      className="mono ui-fs-2xs ui-text-3 ui-truncate"
                      title={singer.path}
                    >
                      {singer.path}
                    </code>
                  )}
                </div>
                <div className="ui-row-tight ui-shrink-0">
                  {singer.voice_type && (
                    <span className="badge">{voiceTypeLabels[singer.voice_type]}</span>
                  )}
                  <span className="badge badge-ai">
                    {singer.supported_languages
                      .map((code) => (code === "zh-yue" ? "YUE" : code.toUpperCase()))
                      .join(" / ")}
                  </span>
                  <span className="badge mono">{tr("voices.parameters", { count: singer.parameters.length })}</span>
                </div>
              </li>
            ))}
          </ul>
        )}
      </div>

      <details className="studio-disclosure">
        <summary className="studio-disclosure-head">
          <span className="studio-disclosure-title">
            <ChevronRight size={13} className="studio-disclosure-chev" />
            <span>{tr("voices.download")}</span>
          </span>
          {catalog.length > 0 && <span className="badge mono">{catalogItems.length} / {catalog.length}</span>}
        </summary>
        <div className="studio-disclosure-body">
          <div className="ui-row-wrap">
            <input
              className="input-box pref-catalog-search"
              aria-label={tr("voices.packages")}
              placeholder={tr("voices.placeholder")}
              value={catalogQuery}
              onChange={(event) => setCatalogQuery(event.target.value)}
            />
            <Select
              label={tr("voices.language")}
              variant="compact"
              searchable={false}
              width="116px"
              value={catalogLanguage}
              options={[
                { value: "", label: tr("voices.allLanguages") },
                { value: "en", label: tr("voices.english") },
                { value: "ja", label: tr("voices.japanese") },
                { value: "zh", label: tr("voices.mandarin") },
                { value: "zh-yue", label: tr("voices.cantonese") },
              ]}
              onChange={setCatalogLanguage}
            />
            <Select
              label={tr("voices.type")}
              variant="compact"
              searchable={false}
              width="116px"
              value={catalogVoiceType}
              options={[
                { value: "", label: tr("voices.allTypes") },
                ...Object.entries(voiceTypeLabels).map(([value, label]) => ({ value, label })),
              ]}
              onChange={setCatalogVoiceType}
            />
            <div className="studio-field">
              <span>{tr("voices.monolingual")}</span>
              <Switch aria-label={tr("voices.monolingual")} checked={singleLanguage} onChange={setSingleLanguage} />
            </div>
          </div>
          {catalogError ? (
            <div className="studio-notice" data-tone="danger">
              {tr("voices.catalogError")}
            </div>
          ) : !catalogItems.length ? (
            <p className="studio-empty">{tr("voices.noReleases")}</p>
          ) : (
            <ul
              className="pref-list pref-list-scroll pref-list-spacious"
              aria-label={tr("voices.available")}
            >
              {catalogItems.map((item) => (
                <li key={item.id} className="set-row">
                  <div className="ui-min-w-0">
                    <div className="ui-fs-xs ui-fw-medium">{item.name}</div>
                    <div className="ui-fs-2xs ui-text-3">
                      {[
                        item.voice_type && voiceTypeLabels[item.voice_type],
                        item.languages.join(" / ").toUpperCase(),
                        available.has(item.id) && tr("voices.installed"),
                      ]
                        .filter(Boolean)
                        .join(" · ")}
                    </div>
                  </div>
                  <a href={item.release_url} className="pill-btn compact" target="_blank" rel="noreferrer">
                    {tr("voices.publisher")}
                  </a>
                </li>
              ))}
            </ul>
          )}
        </div>
      </details>
    </div>
  );
}
