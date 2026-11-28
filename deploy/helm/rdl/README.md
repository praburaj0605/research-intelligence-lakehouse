# Helm chart (EN-3.6)

The Kustomize base (`deploy/k8s/base`) as a Helm chart, for platforms that
install with Helm (Argo CD, Flux, Rancher). It is generated from the base by
`scripts/helm-chart.py`; CI fails if the two differ, so change the base and
run the script, never the templates.

```bash
helm install rdl deploy/helm/rdl -n rdl --create-namespace \
  --set host=research.uni.edu --set image.tag=v0.1.0 \
  --set config.RDL_AUTH__ISSUER=https://idp.uni.edu/realms/research
```

Values: `image.repository`, `image.tag` (default: the chart's app version),
`host`, `replicas.{api,web,worker,statsWorker}`, and `config`, which is the
ConfigMap (every `RDL_*` setting; see `values.yaml` for the defaults).
Everything in `deploy/k8s/README.md` still applies: create the `rdl-secrets`
Secret first, and the same production checks refuse unsafe settings at start-up.
The autoscaler and pinned tags of the production overlay are not part of the
chart; set `replicas` and `image.tag` instead.
