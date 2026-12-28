<!-- source: sdk/zh_CN/enterprise/dns-providers/transip.md blob: 5350a24d600b6400c00214d639876e8977a06064 -->
# TransIP

Checked on 2026-11-22 against the official documentation below. Not tried with a real account. Where to delete a Key Pair was not checked.

## Requirements and cost

- The domain uses TransIP's NS.
- The official documentation does not mention any charge for the API.

## Steps

1. Sign in to the [control panel](https://www.transip.eu/cp/account/api/), click the avatar at the top right > "My account" > "API", and switch "Status" to "On".
2. Under "Key Pairs", enter a label, untick "Whitelisted IP", and add the key pair.
3. Copy the Private Key that is shown, from `-----BEGIN PRIVATE KEY-----` to `-----END PRIVATE KEY-----`. It is shown only once.

## What to enter on the activation page

| Field | What to enter |
| --- | --- |
| Account name | The account name you sign in to TransIP with |
| Private key | The whole text from step 3 |

## Recommended permissions

No option to limit a Key Pair to a domain or to read-only was found. It can manage the whole account, including placing orders. Keep it safe.

## Revoking and replacing

Delete the Key Pair on the same page. To replace it, see the [overview](README.md#replace-or-revoke-a-token).

## Official links

- [Using the TransIP REST API](https://www.transip.eu/knowledgebase/77-using-the-transip-rest-api)
- [REST API documentation](https://api.transip.nl/rest/docs.html)
