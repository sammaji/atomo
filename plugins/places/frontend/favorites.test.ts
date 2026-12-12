import { describe, expect, it } from "vitest";
import { defaultFavorites, defaultLocations, providerLocations, toUri } from "./favorites";

const HOME = "file:///Users/me/";

describe("places defaults", () => {
  it("derives favorites from home when os.paths is missing", () => {
    const f = defaultFavorites("macos", HOME, undefined);
    expect(f[0]).toMatchObject({ uri: HOME, label: "Home" });
    expect(f.find((p) => p.label === "Movies")?.uri).toBe("file:///Users/me/Movies/");
    expect(defaultFavorites("linux", HOME, undefined).some((p) => p.label === "Videos")).toBe(true);
  });

  it("accepts os.paths as paths or URIs, objects or arrays", () => {
    const f = defaultFavorites("linux", HOME, { home: "/home/me", downloads: "file:///data/dl/" });
    expect(f[0]!.uri).toBe("file:///home/me");
    expect(f.find((p) => p.label === "Downloads")?.uri).toBe("file:///data/dl/");
    const g = defaultFavorites("linux", HOME, [{ id: "Desktop", path: "/d" }]);
    expect(g.find((p) => p.label === "Desktop")?.uri).toBe("file:///d");
  });

  it("uses os.platform's well-known folders and leaves out missing ones", () => {
    const f = defaultFavorites("macos", HOME, { home: "file:///Users/me/", desktop: "file:///Users/me/Desktop/", downloads: null }, true);
    expect(f.map((p) => p.label)).toEqual(["Home", "Desktop"]);
  });

  it("falls back to the computer root without volumes", () => {
    expect(defaultLocations(HOME, undefined)).toEqual([{ uri: "file:///", label: "Computer", icon: "drive" }]);
    expect(defaultLocations(HOME, [{ name: "Data", mountPoint: "/Volumes/Data" }])[0]).toMatchObject({ label: "Data", uri: "file:///Volumes/Data" });
    expect(toUri(42, HOME)).toBeNull();
  });

  it("lists browsable providers as locations, with their roots", () => {
    const places = providerLocations(
      [
        { scheme: "file", label: "Local" },
        { scheme: "gdrive", label: "Google Drive", icon: "cloud" },
        { scheme: "zip", label: "Zip", virtual: true },
        { scheme: "dav", label: "WebDAV", authority: "server" },
      ],
      { providers: [{ scheme: "gdrive", label: "Google Drive", available: true, virtual: false }, { scheme: "gone", label: "Gone", available: false }] },
    );
    expect(places).toEqual([
      { uri: "gdrive:///", label: "Google Drive", icon: "cloud" },
      { uri: "dav://server/", label: "WebDAV", icon: "cloud" },
    ]);
  });
});
