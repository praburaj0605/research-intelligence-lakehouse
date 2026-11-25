import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { authConfigFrom } from "./config";
import type { SessionManager } from "./oidc";

afterEach(() => {
  window.history.replaceState(null, "", "/");
  sessionStorage.clear();
  vi.unstubAllGlobals();
});

function fakeManager(user: { access_token: string; expired?: boolean } | null): SessionManager & { calls: string[] } {
  const calls: string[] = [];
  return {
    calls,
    getUser: async () => user,
    signinRedirect: async () => void calls.push("signin"),
    signinRedirectCallback: async () => {
      calls.push("callback");
      return {};
    },
    signoutRedirect: async () => void calls.push("signout"),
  };
}

function stubApi() {
  const T = "11111111-1111-4111-8111-111111111111";
  const fetchMock = vi.fn(async (url: string, _init?: RequestInit) => {
    const body = url.endsWith("/v1/me")
      ? { user_id: T, subject: "s", personal_tenant_id: T, tenants: [] }
      : url.endsWith("/workspaces")
        ? []
        : [];
    return new Response(JSON.stringify(body), { status: 200 });
  });
  vi.stubGlobal("fetch", fetchMock);
  return fetchMock;
}

describe("auth config", () => {
  it("selects OIDC only when authority and client id are both set", () => {
    expect(authConfigFrom({}).mode).toBe("dev");
    expect(authConfigFrom({ VITE_OIDC_AUTHORITY: "https://idp" }).mode).toBe("dev");
    const c = authConfigFrom({ VITE_OIDC_AUTHORITY: "https://idp", VITE_OIDC_CLIENT_ID: "web" });
    expect(c).toEqual({ mode: "oidc", oidc: { authority: "https://idp", clientId: "web", scope: "openid profile email" } });
  });
});

describe("OIDC gate", () => {
  it("offers sign-in when there is no session and starts the redirect", async () => {
    const m = fakeManager(null);
    render(<App sessionManager={m} />);
    await userEvent.click(await screen.findByRole("button", { name: "Sign in with your institution" }));
    expect(m.calls).toEqual(["signin"]);
  });

  it("treats an expired session as signed out", async () => {
    render(<App sessionManager={fakeManager({ access_token: "old", expired: true })} />);
    expect(await screen.findByRole("button", { name: /Sign in/ })).toBeInTheDocument();
  });

  it("completes the redirect callback, cleans the URL and calls the API with the access token", async () => {
    window.history.replaceState(null, "", "/auth/callback?code=abc&state=xyz");
    const fetchMock = stubApi();
    const m = fakeManager({ access_token: "access-123" });
    render(<App sessionManager={m} />);
    expect(await screen.findByRole("heading", { name: "Research projects" })).toBeInTheDocument();
    expect(m.calls).toContain("callback");
    expect(window.location.pathname).toBe("/projects"); // callback URL replaced, then routed
    expect(window.location.search).toBe("");
    const init = fetchMock.mock.calls[0]?.[1] as RequestInit;
    expect((init.headers as Record<string, string>).authorization).toBe("Bearer access-123");
    await userEvent.click(screen.getByRole("button", { name: "Sign out" }));
    expect(m.calls).toContain("signout");
  });

  it("shows an actionable error when the callback fails", async () => {
    window.history.replaceState(null, "", "/auth/callback?error=access_denied");
    const m = fakeManager(null);
    m.signinRedirectCallback = async () => {
      throw new Error("denied");
    };
    render(<App sessionManager={m} />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Sign-in did not complete");
  });
});

describe("dev gate", () => {
  it("signs in with a pasted token and signs out again", async () => {
    stubApi();
    render(<App />);
    await userEvent.type(await screen.findByLabelText("Development token"), "dev-tok");
    await userEvent.click(screen.getByRole("button", { name: "Sign in" }));
    expect(await screen.findByRole("heading", { name: "Research projects" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Sign out" }));
    expect(await screen.findByLabelText("Development token")).toBeInTheDocument();
    expect(sessionStorage.getItem("rdl.devToken")).toBeNull();
  });
});
