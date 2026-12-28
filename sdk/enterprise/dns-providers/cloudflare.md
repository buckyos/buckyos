<!-- source: sdk/zh_CN/enterprise/dns-providers/cloudflare.md blob: e1e51fc9f4baed13ac1ad27cd3bf63aa317cf2fb -->
# Cloudflare

Checked on 2026-11-22 against the official documentation below. Not tried with a real account. There is no official test environment. The exact name of the "resources" section on the page was not checked.

## Requirements and cost

- The domain's DNS is at Cloudflare (the NS are `*.ns.cloudflare.com`).
- The official documentation does not mention any separate charge for API tokens.
- A root domain also works with the access routes that need a CNAME, because Cloudflare flattens a CNAME at the root domain.

## Steps

1. Open the [pre-filled link](https://dash.cloudflare.com/profile/api-tokens?permissionGroupKeys=%5B%7B%22key%22%3A%22dns%22%2C%22type%22%3A%22edit%22%7D%2C%7B%22key%22%3A%22zone%22%2C%22type%22%3A%22read%22%7D%5D&accountId=%2A&zoneId=all&name=BuckyOS%20DNS). Two permissions are already filled in: Zone > DNS > Edit and Zone > Zone > Read. This is the link on the activation page.
2. Change the resources from "All zones" to the one domain you will use.
3. Leave "Token expiration" and "Client IP Address Filtering" empty.
4. Click "Continue to summary", then "Create Token".
5. Copy the token. It is shown only once.

Without the pre-filled link: [My Profile > API Tokens](https://dash.cloudflare.com/profile/api-tokens) > "Create Token", choose the "Edit zone DNS" template, then add Zone > Zone > Read yourself. The DNS permission in the template alone is not enough: the node has to find the domain by name, and the official endpoint `GET /zones` accepts only Zone Read.

## What to enter on the activation page

| Field | What to enter |
| --- | --- |
| API Token | The token copied above. Not the Global API Key |

## Recommended permissions

- Only one domain, and only the two permissions DNS Edit and Zone Read.
- On the DNS page, keep the records BuckyOS uses as "DNS only" (grey cloud). If they are proxied (orange cloud), the check does not pass.

## Revoking and replacing

Delete the token in the [API Tokens](https://dash.cloudflare.com/profile/api-tokens) list. To replace it, see the [overview](README.md#replace-or-revoke-a-token).

## Official links

- [Create an API token](https://developers.cloudflare.com/fundamentals/api/get-started/create-token/)
- [Format of the pre-filled link](https://developers.cloudflare.com/fundamentals/api/how-to/account-owned-token-template/)
- [Permissions required by `GET /zones`](https://developers.cloudflare.com/api/resources/zones/methods/list/)
- [Restrict token use](https://developers.cloudflare.com/fundamentals/api/how-to/restrict-tokens/)
