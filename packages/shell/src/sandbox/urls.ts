// URLs of the `atomo-plugin` protocol: one origin per
// plugin, `atomo-plugin://<label>/` on macOS/Linux and
// `http://atomo-plugin.<label>.localhost/` on Windows. The label is the
// plugin ID as one DNS label (`-` → `-1`, `.` → `-0`); the Rust side
// (`crates/atomo-app/src/plugin_protocol.rs`) decodes it and must agree.

export const PLUGIN_SCHEME = "atomo-plugin";
/** Host of the plugin-agnostic warm spare frame. */
export const SPARE_LABEL = "sandbox";

const ID = /^[a-z0-9][a-z0-9-]*(\.[a-z0-9][a-z0-9-]*)+$/;

export function pluginLabel(id: string): string {
  if (!ID.test(id)) throw new Error(`invalid plugin ID ${id}`);
  const label = id.replace(/[-.]/g, (c) => (c === "-" ? "-1" : "-0"));
  if (label.length > 63) throw new Error(`plugin ID ${id} is too long for a host label`);
  return label;
}

/** `windows`: WebView2 serves custom schemes as `http://<scheme>.localhost`. */
export function protocolUrl(label: string, path: string, windows: boolean): string {
  const p = path.replace(/^\/+/, "");
  return windows ? `http://${PLUGIN_SCHEME}.${label}.localhost/${p}` : `${PLUGIN_SCHEME}://${label}/${p}`;
}

export function pluginUrl(id: string, path: string, windows: boolean): string {
  return protocolUrl(pluginLabel(id), path, windows);
}
