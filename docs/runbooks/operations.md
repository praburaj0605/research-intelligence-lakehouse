# Operations runbook

First response for each alert in `deploy/observability/alerts.yaml`. Every section starts with what to look at, then the usual causes, then what to do. This is a first version: update it after each real incident.

## API errors
Alert: `RdlApiHighErrorRate`. Look at the dashboard panel "Server error ratio", then "Slowest routes". Find the route with the most 5xx and read the API logs for that route (the trace id is in the response header `x-request-id`).
Usual causes: database unreachable or out of connections (`/readyz` fails), a bad deploy, the object store or lake catalogue down. A bad deploy: roll back the image tag (`helm rollback` or the Terraform image variable). Database trouble: check the managed database status first, then connection counts.

## Slow requests
Alert: `RdlApiSlowRequests`. Look at "Slowest routes (p95)". Usual causes: the database is saturated, a large tenant is running heavy exports, the pod is CPU-starved. Check pod CPU and the database's slow-query view before scaling anything.

## No traffic
Alert: `RdlApiNoTraffic`. Either nobody is using the service (quiet night) or metrics stopped. Check `/readyz` from outside and that the OTLP collector is running. If the API is healthy and the collector is down, fix the collector; the API does not depend on it.

## Auth failures
Alert: `RdlAuthFailuresSpike`. Check the identity provider first (expired signing keys, wrong issuer or audience after a config change). If the provider is fine, look at the security events in the platform audit log for the source and routes. A single noisy source can be blocked at the ingress.

## Rate limiting
Alert: `RdlRateLimiting`. Find which caller is limited (API logs show the subject, not the metric). A script in a loop is the usual cause. Raise the limit only if the traffic is legitimate.

## Query failures
Alerts: `RdlQueryFailures`, `RdlInteractiveQueriesSlow`. Look at "Queries per second by outcome". Many timeouts: a very large table or a missing sort order; many errors: the lake catalogue or object store is unavailable. Each failed run has its error in the query-run record, which the project owner can read.
