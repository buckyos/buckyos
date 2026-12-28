<!-- source: sdk/zh_CN/enterprise/dns-providers/godaddy.md blob: 97a5a386f7e6c9c6b76f18838ff9e96d9a3ae881 -->
# GoDaddy

Checked on 2026-11-22 against the official documentation below. Not tried with a real account.

## Requirements and cost

- The domain's DNS is at GoDaddy.
- The account has at least 1 domain (since 2026-04; 10 were required before). The announcement does not mention a charge, and allows 20,000 requests per month and 60 per second.
- The old API Key + Secret (sso-key) is marked as deprecated for the domain APIs. It is not used here.

## Steps

1. Sign in at [developer.godaddy.com/personal-access-token](https://developer.godaddy.com/personal-access-token) and click "Generate Token".
2. Enter any "Token Name", for example BuckyOS.
3. Under "Permissions", expand "Domains & DNS" and select only `domains.domain:read` and `domains.dns:update`.
4. Set "Expires After" to 1 year (the choices are 7, 30, 60 or 90 days, 1 year, or a date no more than 1 year ahead).
5. Click "Create Token", then "Copy Token" in the window that opens. It is shown only once.

## What to enter on the activation page

| Field | What to enter |
| --- | --- |
| Personal Access Token | The token copied above |

## Recommended permissions

- Select only the two permissions above. Do not select the whole "Domains & DNS" group: it includes registering and transferring domains.
- No option to limit the token to a single domain was found. The token works for all domains in the account.

## Revoking and replacing

A token lasts 1 year at most. Replace it before it expires, or the certificate cannot be renewed.

On the [Personal Access Token](https://developer.godaddy.com/personal-access-token) page, click "⋯" to the right of the token > "Revoke" > "Revoke Token". To replace it, see the [overview](README.md#replace-or-revoke-a-token).

## Official links

- [Creating and revoking tokens](https://developer.godaddy.com/docs/api-users/auth/how-to)
- [Authentication methods and permission list](https://developer.godaddy.com/docs/api-users/auth)
- [Announcement that the DNS API works with a single domain](https://www.godaddy.com/resources/news/godaddy-dns-api-now-works-with-a-single-domain)
