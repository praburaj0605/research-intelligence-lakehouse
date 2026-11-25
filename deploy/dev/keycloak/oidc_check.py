"""KI-006: the API against a real identity provider (Keycloak). Stdlib only.

Expects Keycloak at $KC (realm `rdl`, see realm-rdl.json) and the API in
auth.mode=oidc at $API. Test-only users and passwords.
"""
import base64, json, os, sys, time, urllib.error, urllib.parse, urllib.request

KC = os.environ.get("KC", "http://localhost:8081")
API = os.environ.get("API", "http://localhost:8080")


def check(cond, msg):
    print(("PASS " if cond else "FAIL ") + msg)
    if not cond:
        sys.exit(1)


def token(user, password):
    data = urllib.parse.urlencode({"grant_type": "password", "client_id": "rdl-web", "username": user,
                                   "password": password, "scope": "openid email profile"}).encode()
    with urllib.request.urlopen(f"{KC}/realms/rdl/protocol/openid-connect/token", data, timeout=10) as r:
        return json.loads(r.read())["access_token"]


def call(method, path, tok=None, body=None):
    req = urllib.request.Request(API + path, method=method)
    if tok:
        req.add_header("Authorization", f"Bearer {tok}")
    data = None
    if body is not None:
        data = json.dumps(body).encode()
        req.add_header("Content-Type", "application/json")
    try:
        with urllib.request.urlopen(req, data, timeout=10) as r:
            raw = r.read()
            return r.status, json.loads(raw) if raw[:1] in (b"{", b"[") else raw.decode()
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode()


def wait(url, seconds=180):
    end = time.time() + seconds
    while time.time() < end:
        try:
            urllib.request.urlopen(url, timeout=3).read()
            return
        except Exception:
            time.sleep(2)
    sys.exit(f"timed out waiting for {url}")


def main():
    wait(f"{KC}/realms/rdl/.well-known/openid-configuration")
    wait(f"{API}/readyz")
    alice = token("alice", "alice-test-password")
    claims = json.loads(base64.urlsafe_b64decode(alice.split(".")[1] + "=="))
    check("rdl-api" in (claims["aud"] if isinstance(claims["aud"], list) else [claims["aud"]]), "Keycloak token carries the rdl-api audience")
    st, me = call("GET", "/v1/me", alice)
    check(st == 200 and me["subject"] == claims["sub"], "real Keycloak RS256 token accepted (discovery + JWKS)")
    tampered = alice[:-4] + ("AAAA" if not alice.endswith("AAAA") else "BBBB")
    check(call("GET", "/v1/me", tampered)[0] == 401, "tampered signature rejected")
    check(call("GET", "/v1/me", "not-a-token")[0] == 401, "garbage token rejected")

    st, t = call("POST", "/v1/tenants", alice, {"name": "Keycloak lab"})
    check(st == 201, "verified admin creates an organisation")
    tid = t["id"]
    for email in ("bob@uni.example", "mallory@uni.example"):
        check(call("POST", f"/v1/tenants/{tid}/members", alice, {"email": email, "role": "researcher"})[0] == 202, f"invited {email}")

    bob = token("bob", "bob-test-password")
    st, me = call("GET", "/v1/me", bob)
    check(any(x["id"] == tid for x in me["tenants"]), "bob (verified email) joined via invitation")
    mallory = token("mallory", "mallory-test-password")
    st, me = call("GET", "/v1/me", mallory)
    check(all(x["id"] != tid for x in me["tenants"]), "mallory (unverified email) did NOT join")
    check(call("GET", f"/v1/tenants/{tid}/workspaces", mallory)[0] == 404, "unverified invitee cannot reach the tenant")
    print("keycloak check passed")


if __name__ == "__main__":
    main()
