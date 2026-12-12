import { describe, expect, it } from "vitest";
import { isAudio } from "./kind";

describe("isAudio", () => {
  it("trusts the MIME type, then the extension", () => {
    expect(isAudio("audio/mpeg", "x.bin")).toBe(true);
    expect(isAudio("video/mp4", "song.m4a")).toBe(false);
    expect(isAudio("application/octet-stream", "a.flac")).toBe(true);
    expect(isAudio("application/octet-stream", "a.mov")).toBe(false);
  });
});
