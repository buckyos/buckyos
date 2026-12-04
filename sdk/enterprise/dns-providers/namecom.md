<!-- source: sdk/zh_CN/enterprise/dns-providers/namecom.md blob: c7bce2d108175496f28575dc3788a8791c043b61 -->
# Name.com

Checked on 2026-11-22 against the official documentation below. Not tried with a real account. Where the IP whitelist page is was not checked.

## Requirements and cost

- The domain is at Name.com and uses its NS.
- The official documentation does not mention any charge for the API.

## Steps

1. Open "Account Settings" > "Security" > "API Tokens" and create a token. Test and production tokens are separate; you need the "Production" one.
2. Do not add an IP whitelist.
3. If two-step verification is on, turn on "name.com API Access" at the bottom of the "Security" page. Otherwise the API returns Permission Denied.
4. Copy the token.

## What to enter on the activation page

| Field | What to enter |
| --- | --- |
| Username | Your Name.com username, which is not necessarily your email address. Do not add `-test`: that is for the test environment |
| API token | The token copied above |

## Recommended permissions

No option to limit the domains or the permissions was found. The token can manage the whole account.

## Revoking and replacing

Delete the token on the "API Tokens" page. To replace it, see the [overview](README.md#replace-or-revoke-a-token).

## Official links

- [Getting Started](https://docs.name.com/guides/getting-started)
- [Testing environment](https://docs.name.com/guides/testing-environment)
- [Using the API with two-step authentication](https://www.name.com/support/articles/360007989433-using-api-with-two-step-authentication)
