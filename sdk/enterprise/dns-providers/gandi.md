<!-- source: sdk/zh_CN/enterprise/dns-providers/gandi.md blob: 1a5a90d82a04f4cc40e41963f50d023022e8ae91 -->
# Gandi

Checked on 2026-11-22 against the official documentation below. Not tried with a real account. The permission name "Manage domain name technical configurations" comes from DNSControl's code documentation; the official documentation does not list it. **Not checked.**

## Requirements and cost

- The domain uses Gandi LiveDNS.
- The official documentation does not mention any charge for the API.
- The old API Key is deprecated. Use a Personal Access Token (PAT).

## Steps

1. After signing in, click your username at the top right > "Settings", find "Personal Access tokens (PAT)", click "View my personal access tokens", then click "Create a token". You can also open [admin.gandi.net/organizations/account/pat](https://admin.gandi.net/organizations/account/pat) directly.
2. Choose the organization and enter a name (without accents or special characters).
3. Set "Expires in" to 1 year (the choices are 7, 30, 60 or 90 days, or 1 year).
4. For resources, choose "Restrict to selected products" and select your domain.
5. For permissions, tick "Manage domain name technical configurations".
6. Click "Create", then "Copy". The token is shown only once.

## What to enter on the activation page

| Field | What to enter |
| --- | --- |
| Personal Access Token | The token copied above |

## Recommended permissions

Select only your domain, and grant only the permission above.

## Revoking and replacing

A token lasts 1 year at most. Replace it before it expires, or the certificate cannot be renewed.

Click the trash can icon in the "View my personal access tokens" list. The token stops working immediately. To replace it, see the [overview](README.md#replace-or-revoke-a-token).

## Official links

- [Personal Access Token](https://docs.gandi.net/en/managing_an_organization/organizations/personal_access_token.html)
- [API authentication](https://api.gandi.net/docs/authentication)
