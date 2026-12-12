// Image dimensions reported by `atomo.preview-image` (`preview-image.dimensions`
// events) when it decodes an original: the inspector shows them without
// decoding the image a second time. A bounded cache with change listeners.

export interface Dimensions {
  width: number;
  height: number;
}

export class DimensionCache {
  private map = new Map<string, Dimensions>();
  private listeners = new Set<() => void>();
  constructor(private readonly max = 256) {}

  set(uri: string, d: Dimensions): void {
    if (!(d.width > 0 && d.height > 0)) return;
    this.map.delete(uri);
    this.map.set(uri, { width: d.width, height: d.height });
    if (this.map.size > this.max) this.map.delete(this.map.keys().next().value!);
    for (const l of this.listeners) l();
  }

  get(uri: string): Dimensions | undefined {
    return this.map.get(uri);
  }

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };
}
