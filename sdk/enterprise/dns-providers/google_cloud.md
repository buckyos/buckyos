<!-- source: sdk/zh_CN/enterprise/dns-providers/google_cloud.md blob: a9aa1c9209a36fe3cc4a0cc8d23e2b31e4c28cac -->
# Google Cloud DNS

Checked on 2026-11-22 against the official documentation below. Not tried with a real account. The way to narrow the permissions has not been tried.

The activation page detects the provider from the NS; `ns-cloud-*.googledomains.com` is detected as Google Cloud DNS. Domains from the former Google Domains (now Squarespace) may use NS like these too. If the detection is wrong, choose the provider yourself.

## Requirements and cost

- The domain has a public managed zone in Cloud DNS.
- Cloud DNS charges per zone and per query; see [pricing](https://cloud.google.com/dns/pricing).
- Organizations created on or after 2024-05-03 do not allow creating service account keys by default (organization policy `iam.disableServiceAccountKeyCreation`). An organization administrator has to allow it for this project.

## Steps

1. In the project that holds the DNS zone, open "IAM & Admin" > "Service Accounts" and create a service account.
2. Give it a role:
   - Simple: grant "DNS Administrator" (`roles/dns.admin`) on the project.
   - Narrower: grant "DNS Reader" (`roles/dns.reader`) on the project. Then open this zone in Cloud DNS, add the service account as a principal in "Permissions to resources", and choose the DNS Administrator role. The node needs to list zones on the project (`dns.managedZones.list`), and to read records (`dns.resourceRecordSets.list`) and submit changes (`dns.changes.create` plus creating, updating and deleting records) on the zone. The read-only role on the project is for the first of these.
3. Open the service account and click "Keys" > "Add key" > "Create new key". Choose JSON and click "Create". The file downloads automatically and cannot be downloaded again.

## What to enter on the activation page

| Field | What to enter |
| --- | --- |
| Service account key (JSON) | The entire content of the downloaded file |
| Project ID | Optional. The `project_id` in the file is used |

## Recommended permissions

Create a separate service account for this. Do not use the default service account.

## Revoking and replacing

Delete the key on the service account's "Keys" page. Each service account can have at most 10 keys, so you can add the new key before deleting the old one. Keys do not expire by default; organization policies may limit them. To replace it, see the [overview](README.md#replace-or-revoke-a-token).

## Official links

- [Create and delete service account keys](https://docs.cloud.google.com/iam/docs/keys-create-delete)
- [Create service accounts](https://docs.cloud.google.com/iam/docs/service-accounts-create)
- [IAM for individual zones](https://docs.cloud.google.com/dns/docs/zones/iam-per-resource-zones)
- [Cloud DNS permissions](https://docs.cloud.google.com/dns/docs/access-control)
