import { afterEach, describe, expect, it } from "vitest";
import { authConfigFrom } from "./auth/config";
import { runtimeEnv } from "./runtimeConfig";

afterEach(() => {
  delete window.__RDL_CONFIG__;
});

describe("runtime configuration", () => {
  it("overrides build-time values and ignores blanks", () => {
    window.__RDL_CONFIG__ = { VITE_OIDC_AUTHORITY: "https://idp.uni.edu/realms/lab", VITE_OIDC_CLIENT_ID: "rdl-web", VITE_OIDC_SCOPE: "" };
    const env = runtimeEnv();
    expect(authConfigFrom(env)).toEqual({ mode: "oidc", oidc: { authority: "https://idp.uni.edu/realms/lab", clientId: "rdl-web", scope: "openid profile email", idpDomains: {} } });
  });

  it("falls back to development sign-in when nothing is configured", () => {
    expect(authConfigFrom(runtimeEnv()).mode).toBe("dev");
  });
});
