import { describe, expect, it, vi } from "vitest";
import { ApiError, createApiClient } from "./client";

const T = "11111111-1111-4111-8111-111111111111";

function fakeFetch(status: number, body: unknown) {
  return vi.fn(async () => new Response(JSON.stringify(body), { status }));
}

describe("api client", () => {
  it("sends the bearer token and parses valid responses", async () => {
    const f = fakeFetch(200, { user_id: T, subject: "a", personal_tenant_id: T, tenants: [] });
    const api = createApiClient("/api", () => "tok", f as unknown as typeof fetch);
    const me = await api.me();
    expect(me.subject).toBe("a");
    const [url, init] = f.mock.calls[0] as unknown as [string, RequestInit];
    expect(url).toBe("/api/v1/me");
    expect((init.headers as Record<string, string>).authorization).toBe("Bearer tok");
  });

  it("maps API error bodies to ApiError with the server's safe message", async () => {
    const f = fakeFetch(403, { error: { code: "forbidden", message: "Your role does not allow this action." } });
    const api = createApiClient("", () => null, f as unknown as typeof fetch);
    await expect(api.me()).rejects.toMatchObject({ status: 403, code: "forbidden" });
  });

  it("rejects responses that do not match the contract", async () => {
    const f = fakeFetch(200, { user_id: "not-a-uuid" });
    const api = createApiClient("", () => null, f as unknown as typeof fetch);
    await expect(api.me()).rejects.toBeTruthy();
    await expect(api.me()).rejects.not.toBeInstanceOf(ApiError);
  });
});
