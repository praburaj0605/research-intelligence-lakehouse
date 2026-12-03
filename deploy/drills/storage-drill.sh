#!/usr/bin/env bash
# DG-6 storage drill (TD-070): what the platform expects of its object store
# beyond the data path. Runs against RustFS in CI and, unchanged, against an
# institution's own S3-compatible store before go-live.
#
#   S3_ENDPOINT=http://localhost:9000 AWS_ACCESS_KEY_ID=… AWS_SECRET_ACCESS_KEY=… \
#   AWS_DEFAULT_REGION=us-east-1 deploy/drills/storage-drill.sh
#
# It creates two buckets (rdl-drill-<n> and rdl-drill-<n>-backup) and
# removes them at the end. It needs the AWS CLI and python3.
#
#   1. Lifecycle: versioning on; rules that expire noncurrent versions, abort
#      stale multipart uploads and expire quarantine objects are accepted and
#      read back; a deleted object is recovered from its earlier version.
#   2. Tenant-scoped credentials: STS AssumeRole with a session policy for one
#      tenant's prefix can write and read there and nowhere else (the same
#      mechanism as the catalog's vended credentials, KI-022).
#   3. Backup and restore: the bucket is copied to a backup bucket, the
#      originals are deleted, restored from the backup, and every object's
#      SHA-256 matches the manifest taken before.
set -euo pipefail

: "${S3_ENDPOINT:?set S3_ENDPOINT}"
s3() { aws --endpoint-url "$S3_ENDPOINT" "$@"; }
N="${DRILL_ID:-$(date +%s)}"
B="rdl-drill-$N"
BK="$B-backup"
WORK="$(mktemp -d)"
pass=0
ok() { pass=$((pass + 1)); echo "ok   $*"; }
fail() { echo "FAIL $*" >&2; exit 1; }
cleanup() {
  for b in "$B" "$BK"; do
    # Every version and delete marker, then the bucket.
    s3 s3api list-object-versions --bucket "$b" --output json 2>/dev/null \
      | python3 -c 'import json,sys
d=json.load(sys.stdin)
for v in d.get("Versions",[])+d.get("DeleteMarkers",[]): print(v["Key"]+"\t"+v["VersionId"])' \
      | while IFS=$'\t' read -r k v; do s3 s3api delete-object --bucket "$b" --key "$k" --version-id "$v" >/dev/null || true; done
    s3 s3 rb "s3://$b" --force >/dev/null 2>&1 || true
  done
  rm -rf "$WORK"
}
trap cleanup EXIT

T1="tenants/11111111-1111-4111-8111-111111111111"
T2="tenants/22222222-2222-4222-8222-222222222222"
s3 s3 mb "s3://$B" >/dev/null
s3 s3 mb "s3://$BK" >/dev/null

echo "== 1. Lifecycle and versioning"
s3 s3api put-bucket-versioning --bucket "$B" --versioning-configuration Status=Enabled
[ "$(s3 s3api get-bucket-versioning --bucket "$B" --query Status --output text)" = Enabled ] \
  || fail "versioning is not enabled"
ok "versioning enabled"
cat > "$WORK/lifecycle.json" <<'JSON'
{"Rules": [
  {"ID": "noncurrent-30d", "Status": "Enabled", "Filter": {"Prefix": ""},
   "NoncurrentVersionExpiration": {"NoncurrentDays": 30}},
  {"ID": "abort-multipart-1d", "Status": "Enabled", "Filter": {"Prefix": ""},
   "AbortIncompleteMultipartUpload": {"DaysAfterInitiation": 1}},
  {"ID": "quarantine-7d", "Status": "Enabled", "Filter": {"Prefix": "quarantine/"},
   "Expiration": {"Days": 7}}
]}
JSON
s3 s3api put-bucket-lifecycle-configuration --bucket "$B" --lifecycle-configuration "file://$WORK/lifecycle.json"
got="$(s3 s3api get-bucket-lifecycle-configuration --bucket "$B" --output json)"
for id in noncurrent-30d abort-multipart-1d quarantine-7d; do
  grep -q "\"$id\"" <<<"$got" || fail "lifecycle rule $id was not kept: $got"
done
grep -q '"NoncurrentDays": 30' <<<"$got" || fail "noncurrent expiry not kept: $got"
ok "lifecycle rules accepted and read back"
echo "first" > "$WORK/v1"; echo "second" > "$WORK/v2"
K="$T1/projects/p/raw/report.csv"
s3 s3api put-object --bucket "$B" --key "$K" --body "$WORK/v1" >/dev/null
s3 s3api put-object --bucket "$B" --key "$K" --body "$WORK/v2" >/dev/null
s3 s3api delete-object --bucket "$B" --key "$K" >/dev/null
s3 s3api head-object --bucket "$B" --key "$K" >/dev/null 2>&1 && fail "a deleted object is still current"
v1="$(s3 s3api list-object-versions --bucket "$B" --prefix "$K" --output json \
  | python3 -c 'import json,sys; v=[x for x in json.load(sys.stdin).get("Versions",[]) if not x["IsLatest"]]; v.sort(key=lambda x: x["LastModified"]); print(v[-1]["VersionId"] if v else "")')"
[ -n "$v1" ] || fail "no earlier version kept after delete"
s3 s3api get-object --bucket "$B" --key "$K" --version-id "$v1" "$WORK/back" >/dev/null
cmp -s "$WORK/back" "$WORK/v2" || fail "the recovered version is not the last one written"
ok "deleted object recovered from its earlier version"

echo "== 2. Tenant-scoped credentials (STS session policy)"
cat > "$WORK/policy.json" <<JSON
{"Version": "2012-10-17", "Statement": [
  {"Effect": "Allow", "Action": ["s3:GetObject", "s3:PutObject"], "Resource": ["arn:aws:s3:::$B/$T1/*"]},
  {"Effect": "Allow", "Action": ["s3:ListBucket"], "Resource": ["arn:aws:s3:::$B"],
   "Condition": {"StringLike": {"s3:prefix": ["$T1/*"]}}}
]}
JSON
creds="$(s3 sts assume-role --role-arn arn:aws:iam::000000000000:role/rdl-tenant \
  --role-session-name drill --duration-seconds 900 --policy "file://$WORK/policy.json" --output json)"
eval "$(python3 -c 'import json,sys; c=json.load(sys.stdin)["Credentials"]
print("TK=%s TS=%s TT=%s" % (c["AccessKeyId"], c["SecretAccessKey"], c["SessionToken"]))' <<<"$creds")"
as_tenant() { AWS_ACCESS_KEY_ID="$TK" AWS_SECRET_ACCESS_KEY="$TS" AWS_SESSION_TOKEN="$TT" s3 "$@"; }
as_tenant s3api put-object --bucket "$B" --key "$T1/projects/p/raw/own.csv" --body "$WORK/v1" >/dev/null \
  || fail "the tenant cannot write under its own prefix"
as_tenant s3api get-object --bucket "$B" --key "$T1/projects/p/raw/own.csv" "$WORK/own" >/dev/null \
  || fail "the tenant cannot read under its own prefix"
as_tenant s3api list-objects-v2 --bucket "$B" --prefix "$T1/" >/dev/null || fail "the tenant cannot list its prefix"
ok "scoped credentials read, write and list the tenant's own prefix"
s3 s3api put-object --bucket "$B" --key "$T2/projects/p/raw/other.csv" --body "$WORK/v1" >/dev/null
as_tenant s3api get-object --bucket "$B" --key "$T2/projects/p/raw/other.csv" "$WORK/x" >/dev/null 2>&1 \
  && fail "scoped credentials read another tenant's object"
as_tenant s3api put-object --bucket "$B" --key "$T2/projects/p/raw/planted.csv" --body "$WORK/v1" >/dev/null 2>&1 \
  && fail "scoped credentials wrote under another tenant"
as_tenant s3api list-objects-v2 --bucket "$B" --prefix "$T2/" >/dev/null 2>&1 \
  && fail "scoped credentials listed another tenant"
as_tenant s3api list-objects-v2 --bucket "$BK" >/dev/null 2>&1 \
  && fail "scoped credentials reached another bucket"
ok "scoped credentials refused for another tenant and another bucket"
# Control: the same request with a policy that includes the other tenant
# succeeds, so the refusals above come from the session policy.
sed "s#$T1/\*#tenants/*#g" "$WORK/policy.json" > "$WORK/wide.json"
wide="$(s3 sts assume-role --role-arn arn:aws:iam::000000000000:role/rdl-tenant \
  --role-session-name drill-control --duration-seconds 900 --policy "file://$WORK/wide.json" --output json)"
eval "$(python3 -c 'import json,sys; c=json.load(sys.stdin)["Credentials"]
print("WK=%s WS=%s WT=%s" % (c["AccessKeyId"], c["SecretAccessKey"], c["SessionToken"]))' <<<"$wide")"
AWS_ACCESS_KEY_ID="$WK" AWS_SECRET_ACCESS_KEY="$WS" AWS_SESSION_TOKEN="$WT" \
  s3 s3api get-object --bucket "$B" --key "$T2/projects/p/raw/other.csv" "$WORK/x" >/dev/null \
  || fail "control: a wider session policy should read the other tenant's object"
ok "control: a wider session policy reads it, so the policy is what refuses"

echo "== 3. Backup and restore"
for i in 1 2 3 4 5; do
  head -c $((i * 70000)) /dev/urandom > "$WORK/obj$i"
  s3 s3api put-object --bucket "$B" --key "$T1/projects/p/raw/f$i.bin" --body "$WORK/obj$i" >/dev/null
done
manifest() {
  local bucket=$1 dir=$2
  mkdir -p "$dir"
  s3 s3 sync "s3://$bucket/tenants/" "$dir" --only-show-errors
  (cd "$dir" && find . -type f -print0 | sort -z | xargs -0 sha256sum)
}
manifest "$B" "$WORK/before" > "$WORK/before.sha"
s3 s3 sync "s3://$B/tenants/" "s3://$BK/tenants/" --only-show-errors
s3 s3 rm "s3://$B/tenants/" --recursive --only-show-errors
[ -z "$(s3 s3api list-objects-v2 --bucket "$B" --prefix tenants/ --query 'Contents[].Key' --output text | grep -v None || true)" ] \
  || fail "objects remain after the simulated loss"
s3 s3 sync "s3://$BK/tenants/" "s3://$B/tenants/" --only-show-errors
manifest "$B" "$WORK/after" > "$WORK/after.sha"
diff -u "$WORK/before.sha" "$WORK/after.sha" || fail "restored objects differ from the manifest"
[ "$(wc -l < "$WORK/before.sha")" -ge 7 ] || fail "the manifest is too short: $(wc -l < "$WORK/before.sha")"
ok "$(wc -l < "$WORK/before.sha") objects restored from the backup, SHA-256 identical"

echo "storage drill passed ($pass checks)"
