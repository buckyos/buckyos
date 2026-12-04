<!-- source: sdk/zh_CN/enterprise/dns-providers/ovh.md blob: ded6c132da527ec6d988f100a406114fdbea1d51 -->
# OVHcloud

Checked on 2026-11-22 against the official documentation below. Not tried with a real account. All three entry points require signing in; only that the pages exist was confirmed. The activation page can hold only one link; it links to the European one.

## Requirements and cost

- The domain's DNS zone is at OVHcloud.
- The official documentation does not mention any charge for the API.
- There are three entry points. Use the one for the region your account is in. They are not interchangeable.

## Steps

1. Open the page for your region and sign in:
   - Europe: <https://auth.eu.ovhcloud.com/api/createToken>
   - Canada and Asia-Pacific: <https://auth.ca.ovhcloud.com/api/createToken>
   - United States: <https://auth.us.ovhcloud.com/api/createToken>
2. Enter a name (Script name), set "Validity" to "Unlimited", and do not restrict IPs.
3. Under "Rights", add the rules below, with `example.com` replaced by your domain (the name of the DNS zone, not a subdomain):

   | Method | Path |
   | --- | --- |
   | GET | `/domain/zone/example.com/*` |
   | POST | `/domain/zone/example.com/*` |
   | PUT | `/domain/zone/example.com/*` |
   | DELETE | `/domain/zone/example.com/*` |

4. Click "Create keys" and copy the three values.

The node calls only the record endpoints under this path and `refresh`. It does not need `/domain/zone/example.com` itself. The rules have not been tried with a real account.

## What to enter on the activation page

| Field | What to enter |
| --- | --- |
| Region | The entry point you used in step 1 |
| Application key | AK |
| Application secret | AS |
| Consumer key | CK |

## Recommended permissions

Do not use `/*`: that is the whole account.

## Revoking and replacing

In the OVHcloud control panel, open this key under "Identity and Access Management" > "API keys" and click "Delete API key". To replace it, see the [overview](README.md#replace-or-revoke-a-token).

## Official links

- [First Steps with the OVHcloud APIs](https://docs.ovhcloud.com/en/guides/manage-and-operate/api/first-steps) (updated 2026-11-18)
