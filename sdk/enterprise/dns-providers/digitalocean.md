<!-- source: sdk/zh_CN/enterprise/dns-providers/digitalocean.md blob: cfaac4555926c53a7bda2c80bba7398dab1810ac -->
# DigitalOcean

Checked on 2026-11-22 against the official documentation below. Not tried with a real account. The official documentation does not list the choices under "Expiration".

## Requirements and cost

- The domain's DNS is at DigitalOcean (Networking > Domains).
- Cost not checked.

## Steps

1. In the control panel, open "Account" > "API", and click "Generate New Token" on the "Tokens" tab.
2. Enter a name, and set "Expiration" to the longest choice.
3. Under "Scopes", choose "Custom Scopes", find domain, and tick `domain:create`, `domain:read`, `domain:update` and `domain:delete`.
4. Click "Generate Token" and copy the token. It is shown only once.

## What to enter on the activation page

| Field | What to enter |
| --- | --- |
| Personal access token | The token copied above |

## Recommended permissions

- Grant only the four domain scopes. Do not choose "Full Access".
- Permissions only go down to the "domain" category: the token can change every domain in the account.

## Revoking and replacing

If you chose an expiration, replace the token before it expires. Once it has expired, the token disappears from the account.

On the "Tokens" tab, click "…" > "Delete". The scopes cannot be changed after the token is created; to change them, create a new token. To replace it, see the [overview](README.md#replace-or-revoke-a-token).

## Official links

- [Create a Personal Access Token](https://docs.digitalocean.com/reference/api/create-personal-access-token/)
- [Scopes](https://docs.digitalocean.com/reference/api/scopes/)
