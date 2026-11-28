# Connecting an organisation's identity provider

How people sign in (EN-5.1, EN-5.2, EN-5.3; TD-055). This guide is for the
operator of a deployment and the IT team of each organisation that uses it.

## How sign-in is put together

```
browser ──► Keycloak (the deployment's broker, one realm) ──► the organisation's IdP
   ▲             │  issues the only tokens the API trusts         (Entra ID, Okta, Google,
   │             ▼                                                 Shibboleth, ADFS, ...)
   └── web app ◄─┘   API checks issuer, audience, signature, MFA (`amr`), verified email
```

- **One issuer for the API.** The API trusts tokens from the deployment's own
  Keycloak realm only (`RDL_AUTH__ISSUER`). Each organisation's provider is an
  *identity provider* inside that realm, with a short alias such as
  `uni-saml`. The API never needs to know about it.
- **Routing by email domain (EN-5.2).** The web container's
  `RDL_OIDC_IDP_DOMAINS` maps email domains to aliases:
  `RDL_OIDC_IDP_DOMAINS=uni.edu=uni-saml,partner.org=partner-entra`. The
  sign-in page asks for the person's email and sends them straight to their
  organisation's provider (`kc_idp_hint`); sub-domains match their parent
  (`cs.uni.edu` → `uni.edu`), look-alikes do not (`evil-uni.edu`). People
  with other addresses see the realm's normal sign-in page. Only operators
  set this list: an organisation cannot claim another's domain.
- **Roles and organisations** come from the provider's groups through the SSO
  role mapping (TD-033, Workspace settings → Single sign-on). Each guide below
  says how to get a `groups` claim into the Keycloak token.
- **Multi-factor sign-in.** With `RDL_AUTH__REQUIRE_MFA=true` the API needs
  `mfa` in the token's `amr` claim. Pass the provider's MFA result through
  (the guides say how), or let Keycloak ask for a second factor itself
  (Authentication → OTP or WebAuthn in the realm's browser flow).
- **Verified email.** Invitations are accepted only for verified emails
  (ID-004). In each identity provider in Keycloak, turn on *Trust Email* only
  if that provider verifies addresses itself (all the workforce providers
  below do); otherwise leave it off.

## Steps for every provider

1. In the organisation's provider, register an application (OIDC "web" app or
   SAML service provider) with this redirect address:
   `https://<keycloak-host>/realms/<realm>/broker/<alias>/endpoint`
   (SAML: the same address is the Assertion Consumer Service; the entity ID is
   `https://<keycloak-host>/realms/<realm>`).
2. In Keycloak: Identity providers → Add → *OpenID Connect v1.0* (or the
   provider's own type, or *SAML v2.0*) with alias `<alias>`; enter the
   provider's discovery URL or metadata, client id and secret.
3. Add mappers on that identity provider: `email`, `given_name`, `family_name`
   to the user's attributes, and the provider's group claim or attribute to a
   `groups` user attribute; on the `rdl-web` client, a *User Attribute* mapper
   puts `groups` into the access token as a multivalued claim.
4. Set *First login flow* so an existing Keycloak account with the same
   verified email is linked, not duplicated.
5. Add `<domain>=<alias>` to `RDL_OIDC_IDP_DOMAINS` and restart the web pods.
6. Map the groups to roles in Workspace settings → Single sign-on, then sign in
   as a test member of each group.

## Provider notes

**Microsoft Entra ID.** App registrations → New registration, web platform,
the redirect address above; a client secret (or a certificate). Discovery URL
`https://login.microsoftonline.com/<tenant-id>/v2.0/.well-known/openid-configuration`.
Token configuration → *Add groups claim* (security groups; group object ids
are sent, so map ids, not names). A user in more than 200 groups gets no
`groups` claim but a link to Microsoft Graph instead ("overage"); assign
groups to the application to keep the list small (EN-5.6 tracks reading the
overage). MFA: a Conditional Access policy for the app; Entra sends
`amr: ["mfa"]` to Keycloak, which a hardcoded-claim or claim-to-claim mapper
can pass on.

**Okta.** Applications → Create App Integration → OIDC, web application,
the redirect address above. Discovery URL
`https://<org>.okta.com/oauth2/default/.well-known/openid-configuration`
(or your custom authorization server). Add a `groups` claim to the
authorization server with a filter (for example *Starts with* `rdl-`), so only
the platform's groups are sent. MFA: an authentication policy on the app;
Okta reports it in `amr`.

**Google Workspace.** Google Cloud console → APIs & Services → Credentials →
OAuth client ID (web application) with the redirect address above; use
Keycloak's *Google* provider type and set *Hosted domain* to the
organisation's domain, so other Google accounts are refused (Google's `hd`
claim). Google's sign-in sends no groups: map roles per person, or let
Keycloak add a group after first login (EN-5.6 tracks Google Groups through
the Directory API). 2-Step Verification is enforced in the Admin console;
Google does not report it in the token, so ask for a second factor in
Keycloak if MFA is required.

**Auth0.** Applications → Regular Web Application, the redirect address as an
allowed callback. Discovery URL `https://<tenant>.auth0.com/.well-known/openid-configuration`.
Groups or roles reach the token only through an Action that adds a namespaced
claim (for example `https://rdl.example.org/groups`); map that claim in
Keycloak. Make sure `email_verified` is true for database connections before
trusting email.

**Ping Identity (PingOne / PingFederate).** Add an OIDC web application with
the redirect address above; add `email`, `email_verified` and a `groups`
attribute mapping (PingOne: *memberOfGroupNames*). MFA through a sign-on
policy; PingOne reports it in `amr`.

**AWS Cognito.** A user pool app client (confidential, authorization code
grant) with the redirect address as callback URL. Discovery URL
`https://cognito-idp.<region>.amazonaws.com/<pool-id>/.well-known/openid-configuration`.
Groups arrive as `cognito:groups`; map that claim. MFA is configured on the
user pool; Cognito does not put it in `amr`, so ask for a second factor in
Keycloak if MFA is required.

**OneLogin.** Applications → *OpenId Connect (OIDC)*, the redirect address
above, token endpoint authentication *POST*. Discovery URL
`https://<subdomain>.onelogin.com/oidc/2/.well-known/openid-configuration`.
Configure the *Groups* parameter (for example from roles) so a `groups` claim
is sent.

**Keycloak (an organisation's own).** Use the *Keycloak OpenID Connect*
provider type with the other realm's issuer, or skip brokering and point the
deployment straight at it (`RDL_AUTH__ISSUER`) when only one organisation
uses the deployment. This is the setup the CI sign-in test runs.

## Universities: SAML 2.0 (EN-5.3)

Shibboleth, ADFS and the institutions in InCommon and eduGAIN sign in over
SAML. Keycloak is the service provider for all of them.

- **One institution.** Identity providers → *SAML v2.0* → import the
  institution's IdP metadata (URL or file). Send Keycloak's SP metadata
  (`https://<keycloak-host>/realms/<realm>/broker/<alias>/endpoint/descriptor`)
  to the institution's identity team.
- **Attributes.** Request `mail` (urn:oid:0.9.2342.19200300.100.1.3),
  `eduPersonPrincipalName` (urn:oid:1.3.6.1.4.1.5923.1.1.1.6) as the stable
  identifier, `givenName`, `sn`, and for roles `eduPersonEntitlement` or
  `isMemberOf`; map them with *Attribute Importer* mappers (`isMemberOf` to
  `groups`). Many federations release these only to services in the Research
  and Scholarship (R&S) category: register the service there.
- **Name ID.** Prefer `persistent`; use `eduPersonPrincipalName` as the
  Keycloak username, not a transient name ID.
- **MFA.** Ask for the REFEDS MFA profile: set *Requested AuthnContext* to
  `https://refeds.org/profile/mfa`, and add a mapper that turns that context
  into `amr: ["mfa"]`, or require a second factor in Keycloak.
- **ADFS.** Add a relying party trust from Keycloak's SP metadata; claim
  rules send UPN or email as Name ID and group membership as a role claim.
- **Whole federations.** For a handful of institutions, import each IdP as
  above. For a federation with thousands of IdPs (eduGAIN), put a SAML proxy
  such as SATOSA in front of Keycloak, or use a Keycloak extension that loads
  federation metadata; this deployment does not ship one.

## What has been tested

The routing and token checks are covered by tests in this repository; the CI
sign-in check runs against Keycloak. The provider steps above follow each
provider's documentation but have not yet been run with real test tenants
(KI-042): run step 6 for each provider you enable before going live.
