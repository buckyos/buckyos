<!-- source: sdk/zh_CN/enterprise/dns-providers/hetzner.md blob: 503ac2d01966202b28f2806544d9ec21c45ce35a -->
# Hetzner

Checked on 2026-11-22 against the official documentation below. Not tried with a real account. The link on the activation page only goes to the Hetzner Console home page.

## Requirements and cost

- The domain's DNS zone is in a project in Hetzner Console.
- The old DNS Console (dns.hetzner.com) and its API were shut down in 2026-05. Old tokens do not work.
- Cost not checked.

## Steps

1. Open [console.hetzner.com](https://console.hetzner.com/) and go to the project that holds this DNS zone.
2. Click "Security" on the left, then "API tokens" at the top, then "Generate API token".
3. Enter a description, choose "Read & Write" as the permission, and copy the token once it is generated. After you close the window, it cannot be viewed again.

## What to enter on the activation page

| Field | What to enter |
| --- | --- |
| API token | The token copied above |

## Recommended permissions

The token can manage the whole project, including servers. Putting the DNS zone in a separate project narrows the scope.

## Revoking and replacing

Delete the token on the same "API tokens" page. To replace it, see the [overview](README.md#replace-or-revoke-a-token).

## Official links

- [Generating an API token](https://docs.hetzner.com/cloud/api/getting-started/generating-api-token/)
- [Changes with the migration to Hetzner Console](https://docs.hetzner.com/networking/dns/migration-to-hetzner-console/features-and-differences/)
