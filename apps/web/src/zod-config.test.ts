import { describe, expect, it } from "vitest";

describe("zod under the Content-Security-Policy", () => {
  it("never probes `new Function`, which the policy reports as a violation", async () => {
    const real = globalThis.Function;
    let constructed = 0;
    globalThis.Function = new Proxy(real, {
      construct(target, args) {
        constructed++;
        return Reflect.construct(target, args);
      },
      apply(target, self, args) {
        constructed++;
        return Reflect.apply(target, self, args);
      },
    });
    try {
      await import("./zod-config");
      const { z } = await import("zod");
      const Row = z.object({ id: z.string(), n: z.number(), tags: z.array(z.string()) });
      expect(Row.parse({ id: "a", n: 1, tags: ["x"] })).toEqual({ id: "a", n: 1, tags: ["x"] });
      expect(constructed).toBe(0);
    } finally {
      globalThis.Function = real;
    }
  });
});
