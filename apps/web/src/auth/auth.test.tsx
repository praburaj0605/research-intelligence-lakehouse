import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import { authConfigFrom, idpFor, parseIdpDomains } from "./config";
import type { SessionManager } from "./oidc";

afterEach(() => {
  window.history.replaceState(null, "", "/");
  sessionStorage.clear();
  vi.unstubAllGlobals();
});

function fakeManager(user: { access_token: string; expired?: boolean } | null): SessionManager & { calls: string[]; hints: unknown[] } {
  const calls: string[] = [];
  const hints: unknown[] = [];
  return {
    calls,
    hints,
    getUser: async () => user,
    signinRedirect: async (h) => {
      calls.push("signin");
      hints.push(h);
    },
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

describe("sign-in routed by email domain (EN-5.2)", () => {
  it("reads the domain list and ignores malformed entries", () => {
    expect(parseIdpDomains(" Uni.EDU = uni-saml ,other.org=entra-other, bad domain=x, =y, z.org=, a.org=has space")).toEqual({
      "uni.edu": "uni-saml",
      "other.org": "entra-other",
    });
    expect(parseIdpDomains(undefined)).toEqual({});
  });

  it("matches the domain or a parent domain, never a look-alike", () => {
    const d = { "uni.edu": "uni-saml" };
    expect(idpFor("ana@uni.edu", d)).toBe("uni-saml");
    expect(idpFor("Ana@CS.Uni.Edu", d)).toBe("uni-saml");
    expect(idpFor("ana@evil-uni.edu", d)).toBeUndefined();
    expect(idpFor("ana@uni.edu.evil.org", d)).toBeUndefined();
    expect(idpFor("uni.edu", d)).toBeUndefined();
    expect(idpFor("@uni.edu", d)).toBeUndefined();
  });

  it("sends people to their organisation's sign-in, or to the general one", async () => {
    window.__RDL_CONFIG__ = { VITE_OIDC_AUTHORITY: "https://idp.example.org/realms/rdl", VITE_OIDC_CLIENT_ID: "rdl-web", VITE_OIDC_IDP_DOMAINS: "uni.edu=uni-saml" };
    try {
      const m = fakeManager(null);
      render(<App sessionManager={m} />);
      await userEvent.type(await screen.findByLabelText("Institution email"), "ana@cs.uni.edu");
      await userEvent.click(screen.getByRole("button", { name: "Continue" }));
      expect(m.hints[0]).toEqual({ idpHint: "uni-saml", loginHint: "ana@cs.uni.edu" });
      await userEvent.clear(screen.getByLabelText("Institution email"));
      await userEvent.type(screen.getByLabelText("Institution email"), "guest@elsewhere.org");
      await userEvent.click(screen.getByRole("button", { name: "Continue" }));
      expect(m.hints[1]).toEqual({ idpHint: undefined, loginHint: "guest@elsewhere.org" });
      await userEvent.click(screen.getByRole("button", { name: "Sign in another way" }));
      expect(m.hints[2]).toBeUndefined();
    } finally {
      delete window.__RDL_CONFIG__;
    }
  });
});

describe("auth config", () => {
  it("selects OIDC only when authority and client id are both set", () => {
    expect(authConfigFrom({}).mode).toBe("dev");
    expect(authConfigFrom({ VITE_OIDC_AUTHORITY: "https://idp" }).mode).toBe("dev");
    const c = authConfigFrom({ VITE_OIDC_AUTHORITY: "https://idp", VITE_OIDC_CLIENT_ID: "web" });
    expect(c).toEqual({ mode: "oidc", oidc: { authority: "https://idp", clientId: "web", scope: "openid profile email", idpDomains: {} } });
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
