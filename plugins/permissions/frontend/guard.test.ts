import { describe, expect, it } from "vitest";
import { ActivationGuard, GRANT_DELAY_MS } from "./guard";

describe("ActivationGuard", () => {
  it("ignores activation until the delay has passed since it was shown", () => {
    let now = 1000;
    const guard = new ActivationGuard(() => now);
    expect(guard.armed).toBe(false);
    expect(guard.remaining()).toBe(GRANT_DELAY_MS);
    now += GRANT_DELAY_MS - 1;
    expect(guard.armed).toBe(false);
    now += 1;
    expect(guard.armed).toBe(true);
  });

  it("disarms while the window is away and waits again once it is back", () => {
    let now = 0;
    const guard = new ActivationGuard(() => now, 600);
    now = 1000;
    expect(guard.armed).toBe(true);
    guard.suspend();
    expect(guard.armed).toBe(false);
    expect(guard.remaining()).toBe(Number.POSITIVE_INFINITY);
    now = 5000;
    expect(guard.armed).toBe(false);
    guard.rearm();
    expect(guard.armed).toBe(false);
    now = 5599;
    expect(guard.armed).toBe(false);
    now = 5600;
    expect(guard.armed).toBe(true);
  });
});
