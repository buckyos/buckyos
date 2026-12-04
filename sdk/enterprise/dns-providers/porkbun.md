<!-- source: sdk/zh_CN/enterprise/dns-providers/porkbun.md blob: 97c0232bf30f408291b722d5ce08d9f10fb29332 -->
# Porkbun

Checked on 2026-11-22 against the official documentation below. Not tried with a real account.

## Requirements and cost

- The domain is at Porkbun and uses Porkbun's NS.
- The official documentation does not mention any charge for the API.
- API access has to be turned on for each domain separately. The key alone is not enough.

## Steps

1. After signing in, click "ACCOUNT" > "API Access" at the top right.
2. Enter a title, set "Permissions" to "Manage, but no purchases", limit the domains to your domain, and leave the IP addresses empty.
3. Click "Create API Key", and copy the API Key and the Secret Key. The Secret Key is shown only once.
4. Click "ACCOUNT" > "Domain Management", click "Details" to the right of the domain, and turn on "API Access".

## What to enter on the activation page

| Field | What to enter |
| --- | --- |
| API Key | The API Key from step 3. A key that starts with `pk1_sb_` is for testing. Do not use it |
| Secret Key | The Secret Key from step 3 |

## Recommended permissions

- Choose the "Manage, but no purchases" permission and limit the key to your domain.
- You can change the permissions later with the gear icon next to the key.

## Revoking and replacing

Delete the key on the "API Access" page. To replace it, see the [overview](README.md#replace-or-revoke-a-token).

## Official links

- [Getting started with the Porkbun API](https://kb.porkbun.com/article/190-getting-started-with-the-porkbun-api) (updated 2026-10-08)
- [API documentation](https://porkbun.com/api/json/v3/documentation)
