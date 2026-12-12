// Shapes of the contributions to workbench-owned extension points. The JSON
// Schemas that validate them live in `plugins/workbench/atomo-plugin.json`
// (and theming/palette); keep the two in sync.

/** `atomo.workbench/layouts` (exclusive, setting `workbench.layout`). */
export interface LayoutContribution {
  id: string;
  title: string;
  description?: string;
}

/** `atomo.workbench/views`: panels, inspector sections, sidebar views. */
export interface ViewContribution {
  id: string;
  title: string;
  /** `sidebar.primary` | `inspector` | `panel` | `titlebar` | any slot a layout defines. */
  slot: string;
  when?: string;
  icon?: string;
  order?: number;
}

/** `atomo.workbench/tabs`: a kind of tab a plugin can open (`ctx.workbench.openTab({ view })`). */
export interface TabContribution {
  id: string;
  title: string;
  icon?: string;
  /** The tab type is offered (e.g. in the palette) only while this holds. */
  when?: string;
  /**
   * The command that opens this tab type on a resource. A tab restored with
   * the session has no access to its resource; the shell offers to run this
   * command on it to grant access again.
   */
  command?: string;
}

/** `atomo.workbench/locationViews`: list, grid, columns, gallery… */
export interface LocationViewContribution {
  id: string;
  title: string;
  icon?: string;
  /** Short name exposed as `pane.viewMode` (defaults to `id`). */
  mode?: string;
  when?: string;
  order?: number;
}

/** One entry of `atomo.workbench/menus` under a menu ID. */
export interface MenuItemContribution {
  command?: string;
  /** Another menu ID rendered as a submenu (needs `title`). */
  submenu?: string;
  title?: string;
  icon?: string;
  /** `N_name`: sorted by the numeric prefix, then name; `navigation` sorts first. */
  group?: string;
  order?: number;
  when?: string;
  args?: unknown;
}

export type MenusContribution = Record<string, MenuItemContribution[]>;

/** `atomo.workbench/keybindings` and the bindings of a keymap. */
export interface KeybindingContribution {
  command: string;
  /** Default key, e.g. `ctrl+shift+p`, chords `ctrl+k ctrl+s`. `cmd` is ⌘ (meta). */
  key?: string;
  mac?: string;
  win?: string;
  linux?: string;
  when?: string;
  args?: unknown;
}

/** `atomo.workbench/keymaps` (exclusive base keymap, setting `workbench.keymap`). */
export interface KeymapContribution {
  id: string;
  label: string;
  extends?: string;
  bindings: KeybindingContribution[];
}

/** `atomo.workbench/statusBarItems`. */
export interface StatusBarItemContribution {
  id: string;
  text?: string;
  tooltip?: string;
  command?: string;
  args?: unknown;
  alignment: "left" | "right";
  /** Higher is closer to the edge it is aligned to. */
  priority?: number;
  when?: string;
  /** Rendered by a component the plugin registers with `ctx.views.register(id, …)`. */
  component?: boolean;
}

/** `atomo.workbench/toolbarItems`. */
export interface ToolbarItemContribution {
  id: string;
  command?: string;
  args?: unknown;
  title?: string;
  icon?: string;
  /** `navigation` (left of the path bar), `location` (the path bar row), `view`, `search`, or any. */
  group?: string;
  order?: number;
  when?: string;
  component?: boolean;
}

export interface SidebarItem {
  id: string;
  label: string;
  icon?: string;
  uri?: string;
  command?: string;
  args?: unknown;
}

/** `atomo.workbench/sidebarSections`: declarative items, or a registered view. */
export interface SidebarSectionContribution {
  id: string;
  title: string;
  order?: number;
  when?: string;
  /** Render with the component registered under this section's `id`. */
  component?: boolean;
  items?: SidebarItem[];
}

/**
 * `atomo.workbench/sidebarItems`: a row in the sidebar's Extensions group.
 * It runs `command` (a click is a user gesture) or opens `uri`; with
 * `children` it expands.
 */
export interface SidebarItemContribution {
  id: string;
  title: string;
  icon?: string;
  tooltip?: string;
  when?: string;
  order?: number;
  command?: string;
  args?: unknown;
  /**
   * What the command receives as its resource: the folder you are in
   * (`location`) or your home folder (`home`). Without it, the command gets
   * what any gesture gives it.
   */
  resource?: "location" | "home";
  uri?: string;
  children?: SidebarItemContribution[];
}

/** `atomo.theming/colorThemes` (exclusive, setting `theming.colorTheme`). */
export interface ColorThemeContribution {
  id: string;
  label: string;
  kind: "light" | "dark" | "highContrast" | "auto";
  /** CSS variable → value, e.g. `{ "--background": "#fff" }` (see `@atomo/ui/styles.css`). */
  tokens?: Record<string, string>;
  /** For `auto`: theme IDs to follow `prefers-color-scheme` with. */
  light?: string;
  dark?: string;
}

/** `atomo.theming/iconThemes` (exclusive, setting `theming.iconTheme`). */
export interface IconThemeContribution {
  id: string;
  label: string;
  file?: string;
  folder?: string;
  symlink?: string;
  /** Lower-case extension (no dot) → icon name. */
  extensions?: Record<string, string>;
  /** Exact file name → icon name. */
  filenames?: Record<string, string>;
  folderNames?: Record<string, string>;
  /** Icon name → color token. */
  colors?: Record<string, string>;
}

/** `atomo.palette/providers` (federated, prefix-routed). */
export interface PaletteProviderContribution {
  id: string;
  /** Typed first to route to this provider (`>`, `/`, `@`). Empty = the default provider. */
  prefix: string;
  title: string;
  placeholder?: string;
  when?: string;
}

/**
 * `atomo.preview/previewers` (ranked). The previewer's component is
 * an `atomo.workbench/views` contribution with the same `id` in the slot
 * {@link PREVIEWER_SLOT}; the preview host renders it with
 * {@link PreviewerProps} as `props`.
 */
export interface PreviewerContribution {
  id: string;
  title: string;
  /** Which resources it previews: `{ extensions?, mimeTypes?, schemes?, … }`. */
  selector: Record<string, unknown>;
  priority?: "default" | "option" | "fallback";
  surfaces?: Array<"pane" | "quicklook" | "tab">;
  render: "in-realm" | "sandbox" | "webview";
  maxSize?: number;
  streaming?: boolean;
}

/** The views slot previewer components are declared in (never rendered by a layout). */
export const PREVIEWER_SLOT = "atomo.preview.previewers";

/** What the preview host passes to a previewer view (`ViewProps.props`). */
export interface PreviewerProps {
  /** Canonical URI of the resource. */
  uri: string;
  /** Capability URL (`atomo-fs://localhost/<token>/<name>`): one resource, valid while the preview is open; supports Range. */
  url: string;
  entry: import("./protocol").VfsEntry;
  mime: string;
  surface: "pane" | "quicklook" | "tab";
  /** The previewer contribution being rendered. */
  previewer: string;
}

const SURFACES = new Set<string>(["pane", "quicklook", "tab"]);

/** The preview host's props of a previewer view, checked, or null when they are not. */
export function previewerProps(props: Readonly<Record<string, unknown>> | undefined): PreviewerProps | null {
  if (!props) return null;
  const { uri, url, entry, mime, surface, previewer } = props;
  if (typeof uri !== "string" || typeof url !== "string" || typeof mime !== "string" || typeof previewer !== "string") return null;
  if (typeof surface !== "string" || !SURFACES.has(surface) || !entry || typeof entry !== "object") return null;
  return props as PreviewerProps & Readonly<Record<string, unknown>>;
}
