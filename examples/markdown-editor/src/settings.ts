// The plugin's settings and the small state each tab keeps with the session,
// both read defensively: settings come from the user, tab state from a saved
// session that an older version of the plugin may have written.

export const PLUGIN = "example.markdown-editor";
export const OPEN_COMMAND = `${PLUGIN}.open`;
export const EDITOR_TAB = `${PLUGIN}.editor`;

export type ViewMode = "edit" | "split" | "preview";
export const VIEW_MODES: readonly ViewMode[] = ["edit", "split", "preview"];

export const SETTING = {
  defaultView: `${PLUGIN}.defaultView`,
  wrap: `${PLUGIN}.wrap`,
  lineNumbers: `${PLUGIN}.lineNumbers`,
  autosave: `${PLUGIN}.autosave`,
  autosaveDelay: `${PLUGIN}.autosaveDelay`,
} as const;

export interface EditorSettings {
  defaultView: ViewMode;
  wrap: boolean;
  lineNumbers: boolean;
  autosave: boolean;
  /** Seconds of quiet before an autosave. */
  autosaveDelay: number;
}

export const DEFAULT_SETTINGS: EditorSettings = { defaultView: "split", wrap: true, lineNumbers: true, autosave: false, autosaveDelay: 2 };

const isViewMode = (v: unknown): v is ViewMode => typeof v === "string" && (VIEW_MODES as readonly string[]).includes(v);

export function readSettings(get: (key: string) => unknown): EditorSettings {
  const bool = (key: string, fallback: boolean) => {
    const v = get(key);
    return typeof v === "boolean" ? v : fallback;
  };
  const view = get(SETTING.defaultView);
  const delay = get(SETTING.autosaveDelay);
  return {
    defaultView: isViewMode(view) ? view : DEFAULT_SETTINGS.defaultView,
    wrap: bool(SETTING.wrap, DEFAULT_SETTINGS.wrap),
    lineNumbers: bool(SETTING.lineNumbers, DEFAULT_SETTINGS.lineNumbers),
    autosave: bool(SETTING.autosave, DEFAULT_SETTINGS.autosave),
    autosaveDelay: typeof delay === "number" && Number.isFinite(delay) ? Math.min(300, Math.max(1, delay)) : DEFAULT_SETTINGS.autosaveDelay,
  };
}

export interface TabState {
  mode?: ViewMode;
  /** Width of the preview in split mode, in pixels. */
  previewSize?: number;
}

export function tabStateOf(v: unknown): TabState {
  if (!v || typeof v !== "object") return {};
  const o = v as Record<string, unknown>;
  const out: TabState = {};
  if (isViewMode(o.mode)) out.mode = o.mode;
  if (typeof o.previewSize === "number" && Number.isFinite(o.previewSize) && o.previewSize > 0) out.previewSize = Math.round(o.previewSize);
  return out;
}
