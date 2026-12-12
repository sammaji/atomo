import { extension } from "@atomo/sdk";

const AUDIO_EXT = new Set(["mp3", "m4a", "m4b", "aac", "wav", "oga", "ogg", "opus", "flac", "aif", "aiff", "caf"]);

/** Audio by MIME, else by extension (`.ogg` is usually audio). */
export function isAudio(mime: string, name: string): boolean {
  if (mime.startsWith("audio/")) return true;
  if (mime.startsWith("video/")) return false;
  return AUDIO_EXT.has(extension(name));
}
